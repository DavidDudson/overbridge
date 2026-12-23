//! `overbridge start <repo> <id> [--prompt text] [--here] [--unique] [--agent claude] [--zero-comments]`: the work item gets its own
//! workspace, or its existing one is shown.
//!
//! `overbridge start <repo> --task <slug> --prompt <text>` does the same for work with no item yet.
//!
//! `overbridge start <repo> --stack <id1> <id2>...` opens one workspace holding a `gh stack` of one layer per item (see [`stack`]).
//!
//! `overbridge start <repo> <id1> <id2>... --many` runs one `overbridge start` child per item, a few at a time (see [`many`]).

use ob_ws::LaunchRole;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_config::{CONFIG_FILE, ROOT_CONFIG_FILE, parse_yaml, resolve_config};
use ob_git::{Git, GitRead as _, RepoSpec, bare_path};
use ob_mux::TabFocus;
use ob_spawn::capture;
use ob_stacks::worktree_path;
use ob_work::{ItemNames, branch_stamp};
use serde_json::Value;

use crate::Ctx;
use crate::add::{get_repo, scaffold};
use crate::args::{Parsed, parse};
use crate::checkout::{Options, ReboundFrom, checkout};
use crate::failure::Failure;
use crate::layout::tab_spec;
use crate::names;
use crate::new::{Origin, already_exists, check_agent, create_workspace, valid_name};
use crate::opening::{Opening, log, require_tab, verify_agent};
use crate::progress_facts::clear_local_facts;
use crate::rm::{RemoveIo, remove_workspace};
use crate::start_agent::{ItemRef, agent_for, new_agent, require_plugins};
use crate::start_branch::{Probe, Unique, wants_stamp, workspace_of};
use crate::state::{agent_of, read_state_value, read_workspace};
use crate::tab::show_tab;

mod many;
mod stack;

const USAGE: &str = "usage: overbridge start <repo> <id> [--prompt text] [--here] [--unique] [--agent claude] [--zero-comments] | overbridge start <repo> --many <id1> <id2>... [--jobs n] [--wait-seconds n] [--stagger-seconds n] [--prompt text] [--agent claude] [--zero-comments] | overbridge start <repo> --stack <id1> <id2>... [--name slug] [--prompt text] [--agent claude] [--zero-comments] | overbridge start <repo> --task <slug> --prompt <text> [--agent claude] [--zero-comments]\n  --zero-comments / --no-zero-comments: the new workspace's agent writes no comments or docs edits (or may, over the repo's agent.zero-comments)";

/// How long a git call may run: `RUN_TIMEOUT_MS` of `src/util.ts`.
const GIT_LIMIT: Duration = Duration::from_mins(15);

/// The branch prefix of work with no item yet.
const TASK_PREFIX: &str = "task/";

/// What a caller gave besides the repo and the item.
struct Flags<'flags> {
    prompt: Option<&'flags str>,
    here: bool,
    unique: bool,
    agent: Option<&'flags str>,
    zero_comments: Option<bool>,
}

/// The prompt a caller passed, and the one a newly opened tab falls back to without it.
#[derive(Clone, Copy)]
struct Prompts<'prompts> {
    prompt: Option<&'prompts str>,
    default: Option<&'prompts str>,
}

/// The settings the item's repo resolves to: its committed `overbridge.yml` under the root config's layers.
fn committed_config(ctx: &Ctx<'_>, spec: &RepoSpec, default: &str) -> Result<Value, Failure> {
    let file = format!("{}:{CONFIG_FILE}", spec.name);
    let bare = bare_path(&ctx.env.root, &spec.name);
    let mut show = Command::new("git");

    show.arg("-C")
        .arg(&bare)
        .arg("show")
        .arg(format!("origin/{default}:{CONFIG_FILE}"));
    let committed = capture(&mut show, GIT_LIMIT)
        .ok()
        .filter(|done| done.success)
        .map(|done| parse_yaml(&done.stdout, &file))
        .transpose()
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let layers = ob_cli::load_root_layers(&ctx.env.root.join(ROOT_CONFIG_FILE))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let owner = ob_cli::repos::owner_of(ctx.env, &layers, &spec.name)
        .ok_or_else(|| Failure::say(format!("{}: cannot read repos.toml", spec.name)))?;

    resolve_config(
        committed.as_ref(),
        Some(&spec.name),
        &file,
        &layers,
        owner.as_deref(),
    )
    .map_err(|fault| Failure::say(fault.to_string()))
}

/// The `project-management` block of `repo`'s resolved settings.
fn project_management<'config>(
    config: &'config Value,
    (repo, default): (&str, &str),
) -> Result<&'config Value, Failure> {
    config
        .get("projectManagement")
        .filter(|found| !found.is_null())
        .ok_or_else(|| {
            Failure::say(format!(
                "{repo}: no project-management in {CONFIG_FILE} on {default} or in the root {ROOT_CONFIG_FILE}"
            ))
        })
}

/// Fetch `spec`'s bare clone once, printing what git says.
fn fetch_once(ctx: &mut Ctx<'_>, spec: &RepoSpec) -> Result<(), Failure> {
    let mut said = Vec::new();
    let fetched = ob_git::fetch(&ctx.env.root, spec, GIT_LIMIT, &mut |line| {
        said.push(line.to_owned());
    });

    for line in said {
        log(ctx, &line);
    }

    fetched.map_err(|fault| Failure::say(fault.to_string()))
}

/// `git -C dir args` succeeded.
fn git_ok(ctx: &Ctx<'_>, dir: &Path, args: &[&str]) -> bool {
    let mut command = Command::new("git");

    command.arg("-C").arg(dir).args(args);

    if let Some(path) = (ctx.var)("PATH") {
        command.env("PATH", path);
    }

    capture(&mut command, GIT_LIMIT).is_ok_and(|done| done.success)
}

/// What `start` resolved about the item before it touches a workspace.
struct Item<'item> {
    id: &'item str,
    names: ItemNames<'item>,
    title: String,
}

/// The branch the item is put on: its plain name, or one with a time stamp when the plain one is taken by a dead branch (`branch.unique`).
fn start_branch(
    ctx: &mut Ctx<'_>,
    spec: &RepoSpec,
    item: &Item<'_>,
    (config, state): (&Value, &Value),
    force: bool,
) -> Result<String, Failure> {
    let said = Failure::say;
    let plain = item
        .names
        .branch_name(item.id, &item.title, None)
        .map_err(said)?;
    let mode = Unique::of(config);
    let bare = bare_path(&ctx.env.root, &spec.name);
    let probe = Probe {
        var: ctx.var,
        bare: &bare,
    };
    let id_of = |branch: &str| item.names.id_from_branch(branch).unwrap_or_default();
    let held = workspace_of(state, (&spec.name, &plain), ctx.now_ms, &id_of);
    let stamped = wants_stamp(mode, force, held.as_deref(), || probe.exists(&plain));

    if !stamped {
        if held.is_none() && probe.exists(&plain) {
            return Err(Failure::say(format!(
                "branch {plain} already exists and no workspace holds {}; branch.unique is never, so pass --unique for a new branch",
                item.id
            )));
        }

        return Ok(plain);
    }
    let stamp = branch_stamp(ctx.now_ms);
    let stamped = item
        .names
        .branch_name(item.id, &item.title, Some(&stamp))
        .map_err(said)?;

    // a holder is joined, not given a new branch
    if held.is_none() && probe.exists(&stamped) {
        return Err(Failure::say(format!(
            "branch {stamped} already exists; try again in a minute"
        )));
    }

    if held.is_none() && probe.exists(&plain) {
        log(
            ctx,
            &format!(
                "branch {plain} exists and no workspace holds it, so starting {stamped}; to carry it on: overbridge checkout {} {plain}",
                spec.name
            ),
        );
    }

    Ok(stamped)
}

/// Move workspace `ws`'s claim on `repo` from `claim` to the item's `branch`, in place. A task branch is the base, so its commits and
/// uncommitted changes carry over, and it is deleted afterwards when the item branch holds everything it had (`git branch -d` refuses
/// otherwise, and the branch is kept). Any other claim must be clean, since the item's branch then starts from the default branch and nothing
/// carries over.
fn rebind(
    ctx: &mut Ctx<'_>,
    (ws, repo): (&str, &str),
    (id, branch): (&str, &str),
    claim: &Value,
) -> Result<(), Failure> {
    let tree = worktree_path(&ctx.env.root, ws, repo);
    let old = claim
        .get("branch")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty());
    let pr = claim.get("pr").and_then(Value::as_u64);
    let task = old.is_some_and(|name| name.starts_with(TASK_PREFIX)) && pr.is_none();

    if !task {
        let git = Git::default();

        if git.is_dirty(&tree) || git.has_unpushed(&tree) {
            let on = old.map_or_else(String::new, |name| format!(" on {name}"));

            return Err(Failure::say(format!(
                "{ws}/{repo} has uncommitted changes or unpushed commits{on}; commit and push them, or run without --here"
            )));
        }
    }
    let options = Options {
        base: task.then_some("HEAD"),
        rebound_from: old.map(|name| ReboundFrom {
            branch: name.to_owned(),
            pr,
        }),
        fetch: false,
    };

    checkout(ctx, (ws, repo), branch, &options)?;
    // the bar's checks and reviews were for the old branch
    clear_local_facts(ctx, ws);

    if let Some(name) = old.filter(|_name| task) {
        if git_ok(ctx, &tree, &["branch", "-d", name]) {
            log(ctx, &format!("deleted {name}"));
        } else {
            log(ctx, &format!("kept {name}: it has commits not on {branch}"));
        }
    }
    log(ctx, &format!("{ws}/{repo} now on {id}"));

    Ok(())
}

/// The name a new workspace asks for.
#[derive(Clone, Copy)]
enum Name<'open> {
    /// This name or none: the user chose it.
    Exact(&'open str),
    /// This name, else the first free one after it.
    From(&'open str),
}

/// What `open_workspace` is asked for: the workspace, the repo it holds and the branch it claims; its first message; the agent and
/// zero-comments mode a new one gets; and the `gh stack` it is given, when it holds one.
#[derive(Clone, Copy)]
struct Opened<'open> {
    name: Name<'open>,
    repo: &'open str,
    branch: &'open str,
    prompts: Prompts<'open>,
    agent: Option<&'open str>,
    zero_comments: Option<bool>,
    layers: Option<stack::Layers<'open>>,
    /// What the workspace is for.
    topic: &'open str,
    /// Whether a claimed branch other than `branch` is still this work.
    same: &'open dyn Fn(&str) -> bool,
    /// Whether `branch` is named after the workspace (`task/<name>`), so it follows the name picked.
    task: bool,
}

impl<'open> Opened<'open> {
    fn wanted<'ask>(&self, branch: &'ask str) -> names::Wanted<'ask>
    where
        'open: 'ask,
    {
        names::Wanted {
            repo: self.repo,
            branch,
            topic: self.topic,
            same: self.same,
        }
    }
}

/// The name the agent of a `start` is chosen for: `name` when its workspace is for `topic`, else one no workspace has, so an
/// unrelated workspace of that name does not lend the new one its agent.
fn agent_name(ctx: &Ctx<'_>, name: &str, topic: &str) -> Result<String, Failure> {
    let ours = read_state_value(ctx)?.is_some_and(|state| {
        state
            .get("workspaces")
            .and_then(|all| all.get(name)?.get("topic")?.as_str())
            == Some(topic)
    });

    if ours {
        Ok(name.to_owned())
    } else {
        names::free_name(ctx, name)
    }
}

/// The record of workspace `name` when it has the claim `at` asks for.
fn joinable(
    ctx: &Ctx<'_>,
    at: &Opened<'_>,
    (name, branch): (&str, &str),
) -> Result<Option<serde_json::Map<String, Value>>, Failure> {
    Ok(read_state_value(ctx)?
        .as_ref()
        .and_then(|state| state.get("workspaces")?.get(name)?.as_object().cloned())
        .filter(|held| names::holds_claim(held, at.wanted(branch), ctx.now_ms)))
}

/// A workspace's name, the branch it claims and, when it already existed, its record.
type Claimed = (String, String, Option<serde_json::Map<String, Value>>);

/// The workspace for `at`: a live one that already has its claim, to join (with its record), else a new one, just created under a
/// name no workspace and no branch has had.
fn claim_name(ctx: &mut Ctx<'_>, at: &Opened<'_>) -> Result<Claimed, Failure> {
    let (Name::Exact(base) | Name::From(base)) = at.name;

    // the workspace for this work may sit after a name that has since come free
    let made = read_state_value(ctx)?
        .and_then(|state| names::working_on(&state, at.wanted(at.branch), ctx.now_ms))
        .filter(|name| matches!(at.name, Name::From(_)) || name == base);

    if let Some(name) = made
        && let Some(held) = joinable(ctx, at, (&name, at.branch))?
    {
        return Ok((name, at.branch.to_owned(), Some(held)));
    }

    for name in names::candidates(base) {
        let branch = if at.task {
            format!("{TASK_PREFIX}{name}")
        } else {
            at.branch.to_owned()
        };
        if let Some(held) = joinable(ctx, at, (&name, &branch))? {
            return Ok((name, branch, Some(held)));
        }

        if !names::is_taken(ctx, &name)? {
            let repos = [at.repo.to_owned()];
            let made = create_workspace(
                ctx,
                &name,
                &repos,
                at.agent,
                (at.zero_comments, Origin::Fresh(Some(at.topic))),
            );

            match made {
                Ok(()) => return Ok((name, branch, None)),
                // a start that lost the race to create it joins the winner's workspace
                Err(Failure::Message(text)) if text == already_exists(&name) => {}
                Err(fault) => return Err(fault),
            }
            if let Some(held) = joinable(ctx, at, (&name, &branch))? {
                return Ok((name, branch, Some(held)));
            }
        }

        if matches!(at.name, Name::Exact(_)) {
            break;
        }
    }

    Err(Failure::say(already_exists(base)))
}

/// Create a workspace holding `repo` on `branch` and open its tab in the background, or show the tab of the one that already has that
/// claim, since you asked for it.
fn open_workspace(ctx: &mut Ctx<'_>, at: &Opened<'_>) -> Result<(), Failure> {
    let Opened {
        repo,
        prompts,
        agent,
        zero_comments,
        layers,
        ..
    } = *at;
    let (name, branch, existing) = claim_name(ctx, at)?;
    let (name, branch) = (name.as_str(), branch.as_str());

    if let Some(held) = existing {
        log(ctx, &format!("{name} already exists"));
        let runs = agent_of(&held)?;

        if let Some(asked) = agent.filter(|asked| *asked != runs) {
            log(
                ctx,
                &format!("{name} runs {runs}; --agent {asked} applies only to a new workspace"),
            );
        }

        let kept = held.get("zeroComments").and_then(Value::as_bool);

        if let Some(asked) = zero_comments.filter(|asked| kept.is_some_and(|had| had != *asked)) {
            let sign = if asked { "" } else { "no-" };

            log(
                ctx,
                &format!("--{sign}zero-comments applies only to a new workspace"),
            );
        }
        show_tab(ctx, name, prompts.prompt, prompts.default)?;
        drop(writeln!(ctx.out, "{name}"));

        return Ok(());
    }
    let claimed = checkout(
        ctx,
        (name, repo),
        branch,
        &Options {
            fetch: false,
            ..Options::plain()
        },
    )
    .and_then(|()| layers.map_or(Ok(()), |built| stack::build(ctx, (name, repo), &built)));

    if let Err(fault) = claimed {
        // a refused claim must not leave an empty workspace behind
        let mut io = RemoveIo {
            err: &mut *ctx.err,
            mux: ctx.mux,
            var: ctx.var,
            obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
        };

        match remove_workspace(ctx.env, name, true, &mut io) {
            Ok(()) => drop(names::forget(&ctx.env.meta(), name)),
            Err(why) => log(ctx, &format!("warning: {why}")),
        }

        return Err(fault);
    }
    scaffold(ctx, name)?;
    let record = read_workspace(ctx, name)?;
    let first = prompts.prompt.or(prompts.default);

    require_tab(
        ctx,
        &Opening {
            ws: name,
            record: &record,
            prompt: first,
            resume: false,
            focus: TabFocus::Background,
            role: LaunchRole::Implementer,
        },
    )?;
    drop(writeln!(ctx.out, "{name}"));
    let cwd = tab_spec(ctx, name, &record, (LaunchRole::Implementer, first), false)?
        .main
        .cwd;

    verify_agent(ctx, name, &cwd, first)
}

/// `overbridge start <repo> <id>`.
fn start(ctx: &mut Ctx<'_>, (repo, id): (&str, &str), flags: &Flags<'_>) -> Result<(), Failure> {
    let spec = get_repo(ctx, repo)?;

    fetch_once(ctx, &spec)?;
    let default = ob_git::default_branch(&ctx.env.root, &spec, GIT_LIMIT)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let config = committed_config(ctx, &spec, &default)?;
    let block = project_management(&config, (repo, &default))?;
    let bare = bare_path(&ctx.env.root, repo);
    let path = (ctx.var)("PATH");
    let names = ItemNames::new(block, &bare, path.as_deref()).map_err(Failure::say)?;
    let title = names
        .title(id)
        .map_err(Failure::say)?
        .ok_or_else(|| Failure::say(format!("{id}: not found in {}", names.tracker())))?;
    let name = names.workspace_name(id, repo).map_err(Failure::say)?;

    if !valid_name(&name) {
        return Err(Failure::say(format!(
            "invalid workspace name '{name}' for {id}"
        )));
    }
    let default_prompt = format!("/loop-item {id}");
    let prompts = Prompts {
        prompt: flags.prompt,
        default: Some(&default_prompt),
    };
    let state = read_state_value(ctx)?.unwrap_or_else(|| serde_json::json!({"workspaces": {}}));
    let item = Item { id, names, title };
    let branch = start_branch(ctx, &spec, &item, (&config, &state), flags.unique)?;
    let bound = ctx.env.name.clone().filter(|found| !found.is_empty());
    let claim = bound.as_deref().and_then(|ws| {
        state
            .get("workspaces")?
            .get(ws)?
            .get("repos")?
            .get(repo)
            .filter(|held| held.is_object())
    });

    if let Some((ws, claim)) = bound.as_deref().zip(claim) {
        let old = claim
            .get("branch")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        let task =
            old.is_some_and(|name| name.starts_with(TASK_PREFIX)) && claim.get("pr").is_none();

        if old != Some(branch.as_str()) && (flags.here || task) {
            rebind(ctx, (ws, repo), (id, &branch), claim)?;

            if flags.prompt.is_some_and(|text| !text.is_empty()) {
                log(ctx, &format!("{ws} already has its agent; prompt not sent"));
            }
            drop(writeln!(ctx.out, "{ws}"));

            return Ok(());
        }
    }
    let id_of = |found: &str| item.names.id_from_branch(found).unwrap_or_default();

    // a re-bind opens no tab, so the plugin check waits until the target is known
    if let Some(holder) = workspace_of(&state, (repo, &branch), ctx.now_ms, &id_of) {
        let agent = agent_for(ctx, &holder, flags.agent)?;

        require_plugins(ctx, &agent)?;
        log(ctx, &format!("{id} is in {holder}"));
        show_tab(ctx, &holder, prompts.prompt, prompts.default)?;
        drop(writeln!(ctx.out, "{holder}"));

        return Ok(());
    }
    let asks = agent_name(ctx, &name, &item_topic(repo, id))?;
    let agent = new_agent(
        ctx,
        &asks,
        flags.agent,
        &ItemRef {
            names: &item.names,
            id,
        },
    )?;

    open_workspace(
        ctx,
        &Opened {
            name: Name::From(&name),
            repo,
            branch: &branch,
            prompts,
            agent: agent.as_deref(),
            zero_comments: flags.zero_comments,
            layers: None,
            topic: &item_topic(repo, id),
            same: &|held| item.names.id_from_branch(held).unwrap_or_default() == id,
            task: false,
        },
    )
}

/// Which flags make this start a mistake.
fn refuse(parsed: &Parsed) -> Result<(), Failure> {
    check_agent(parsed.value("agent"))?;

    if parsed.flag("zero-comments") && parsed.flag("no-zero-comments") {
        return Err(Failure::say(
            "--zero-comments and --no-zero-comments cannot be combined",
        ));
    }

    if parsed.value("name").is_some() && !parsed.flag("stack") && !parsed.flag("many") {
        return Err(Failure::say("--name only goes with --stack"));
    }

    Ok(())
}

const TASK_USAGE: &str = "usage: overbridge start <repo> --task <slug> --prompt <text>";

/// `overbridge start <repo> --task <slug> --prompt <text>`: work with no item yet, such as filing a ticket or a spike. The workspace is
/// named `slug` and holds `repo` on a new claimed `task/<slug>` branch; its agent starts with `prompt`, since there is no item to read.
fn start_task(
    ctx: &mut Ctx<'_>,
    (repo, slug): (&str, &str),
    prompt: &str,
    flags: &Flags<'_>,
) -> Result<(), Failure> {
    if !valid_name(slug) {
        return Err(Failure::say(format!(
            "invalid task name '{slug}': use letters, digits, '.', '_' and '-'"
        )));
    }

    if prompt.trim().is_empty() {
        return Err(Failure::say(
            "a task needs --prompt: say what the workspace's Claude should do",
        ));
    }
    let runs = agent_for(ctx, slug, flags.agent)?;

    require_plugins(ctx, &runs)?;
    let spec = get_repo(ctx, repo)?;

    fetch_once(ctx, &spec)?;
    let branch = format!("{TASK_PREFIX}{slug}");

    open_workspace(
        ctx,
        &Opened {
            name: Name::From(slug),
            repo,
            branch: &branch,
            prompts: Prompts {
                prompt: Some(prompt),
                default: Some(prompt),
            },
            agent: flags.agent,
            zero_comments: flags.zero_comments,
            layers: None,
            topic: &format!("task:{repo}:{slug}"),
            same: &|held| held.starts_with(TASK_PREFIX),
            task: true,
        },
    )
}

/// The topic of a workspace started for item `id` of `repo`.
fn item_topic(repo: &str, id: &str) -> String {
    format!("item:{repo}:{id}")
}

/// `start <repo> <id>... --many`: no other mode, and at least one id.
fn start_many(
    ctx: &mut Ctx<'_>,
    parsed: &Parsed,
    zero_comments: Option<bool>,
) -> Result<(), Failure> {
    let [repo, ids @ ..] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if parsed.flag("stack")
        || parsed.value("task").is_some()
        || parsed.flag("here")
        || parsed.value("name").is_some()
        || ids.is_empty()
    {
        return Err(Failure::say(USAGE));
    }

    many::start_many(
        ctx,
        repo,
        ids,
        &many::ManyFlags {
            prompt: parsed.value("prompt"),
            agent: parsed.value("agent"),
            zero_comments,
            jobs: parsed.value("jobs"),
            wait_seconds: parsed.value("wait-seconds"),
            stagger_seconds: parsed.value("stagger-seconds"),
        },
    )
}

/// `start <repo> <id1> <id2>... --stack`: at least two ids, no other mode.
fn start_stack(
    ctx: &mut Ctx<'_>,
    parsed: &Parsed,
    zero_comments: Option<bool>,
) -> Result<(), Failure> {
    let [repo, ids @ ..] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    if parsed.value("task").is_some() || parsed.flag("here") || ids.len() < 2 {
        return Err(Failure::say(USAGE));
    }

    stack::start_stack(
        ctx,
        repo,
        ids,
        &stack::StackFlags {
            name: parsed.value("name"),
            prompt: parsed.value("prompt"),
            agent: parsed.value("agent"),
            zero_comments,
        },
    )
}

/// `overbridge start`. No TypeScript handler is left to take over, so a state file the Rust cannot read is said here.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    run_modes(ctx, words).map_err(|failure| match failure {
        Failure::Fallback => Failure::say("state.json is unreadable or not shaped as expected"),
        Failure::Message(text) => Failure::Message(text),
        Failure::Reported => Failure::Reported,
    })
}

fn run_modes(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(
        words,
        &[
            "prompt",
            "task",
            "name",
            "agent",
            "jobs",
            "wait-seconds",
            "stagger-seconds",
        ],
        &[
            "stack",
            "here",
            "many",
            "zero-comments",
            "no-zero-comments",
            "unique",
        ],
    )?;

    refuse(&parsed)?;
    let zero_comments = if parsed.flag("zero-comments") {
        Some(true)
    } else if parsed.flag("no-zero-comments") {
        Some(false)
    } else {
        None
    };

    if parsed.flag("many") {
        return start_many(ctx, &parsed, zero_comments);
    }

    if parsed.flag("stack") {
        return start_stack(ctx, &parsed, zero_comments);
    }

    if let Some(slug) = parsed.value("task") {
        let (Some(prompt), [repo]) = (parsed.value("prompt"), parsed.positionals.as_slice()) else {
            return Err(Failure::say(TASK_USAGE));
        };

        if parsed.flag("here") {
            return Err(Failure::say(TASK_USAGE));
        }

        return start_task(
            ctx,
            (repo, slug),
            prompt,
            &Flags {
                prompt: Some(prompt),
                here: false,
                unique: false,
                agent: parsed.value("agent"),
                zero_comments,
            },
        );
    }
    let [repo, id] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    if parsed.flag("here") && zero_comments.is_some() {
        return Err(Failure::say(
            "--zero-comments and --no-zero-comments apply to a new workspace, so they do not go with --here",
        ));
    }

    start(
        ctx,
        (repo, id),
        &Flags {
            prompt: parsed.value("prompt"),
            here: parsed.flag("here"),
            unique: parsed.flag("unique"),
            agent: parsed.value("agent"),
            zero_comments,
        },
    )
}
