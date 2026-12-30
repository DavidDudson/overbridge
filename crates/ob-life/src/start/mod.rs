//! `overbridge start <repo> <id> [--prompt text] [--base branch] [--here] [--unique] [--agent claude]`: the work item gets its own workspace, or its existing one
//! is shown.
//!
//! `overbridge start <repo> --task <slug> --prompt <text>` does the same for work with no item yet.
//! `overbridge start <repo> --fix-main` is a task whose prompt is built from the red default branch.
//!
//! `overbridge start <repo> --stack <id1> <id2>...` opens one workspace holding a `gh stack` of one layer per item (see [`stack`]).
//!
//! `overbridge start <repo> <id1> <id2>... --many` runs one `overbridge start` child per item, a few at a time (see [`many`]).

use ob_ws::LaunchRole;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_config::{CONFIG_FILE, ROOT_CONFIG_FILE, parse_yaml, resolve_config};
use ob_fs::read_json;
use ob_git::{Git, GitRead as _, RepoSpec, bare_path};
use ob_spawn::capture;
use ob_stacks::worktree_path;
use ob_work::{ItemNames, branch_stamp};
use serde_json::Value;

use crate::Ctx;
use crate::add::{get_repo, scaffold};
use crate::args::{Parsed, parse};
use crate::checkout::{Options, ReboundFrom, checkout};
use crate::failure::Failure;
use crate::names;
use crate::new::{Origin, already_exists, check_agent, create_workspace, valid_name};
use crate::opening::{Opening, log, require_tab};
use crate::progress_facts::clear_local_facts;
use crate::rm::{RemoveIo, remove_workspace};
use crate::start_agent::{ItemRef, agent_for, new_agent, require_plugins};
use crate::start_branch::{Probe, Unique, wants_stamp, workspace_of};
use crate::state::{agent_of, read_state_value, with_state};
use crate::tab::show_tab;
use crate::watch_deliver::can_open;

mod fix_main;
mod many;
mod stack;

pub(crate) use many::read_pressure;

const USAGE: &str = "usage: overbridge start <repo> <id> [--prompt text] [--here] [--unique] [--local-dir] [--agent claude] | overbridge start <repo> --many <id1> <id2>... [--jobs n] [--wait-seconds n] [--stagger-seconds n] [--prompt text] [--agent claude] | overbridge start <repo> --stack <id1> <id2>... [--name slug] [--prompt text] [--agent claude] | overbridge start <repo> --task <slug> --prompt <text> [--local-dir] [--agent claude] | overbridge start <repo> --fix-main [--agent claude]";

/// How long a git call may run.
const GIT_LIMIT: Duration = Duration::from_mins(15);

/// The branch prefix of work with no item yet.
const TASK_PREFIX: &str = "task/";

/// What a caller gave besides the repo and the item.
struct Flags<'flags> {
    prompt: Option<&'flags str>,
    here: bool,
    unique: bool,
    agent: Option<&'flags str>,
    /// The branch of origin a new branch is cut from, instead of the default.
    base: Option<&'flags str>,
    /// A new workspace may read `guard.local-dirs`.
    local_dir: bool,
}

/// The prompt a caller passed, and the one a newly opened tab falls back to without it.
#[derive(Clone, Copy)]
struct Prompts<'prompts> {
    prompt: Option<&'prompts str>,
    default: Option<&'prompts str>,
}

/// The settings `repo` resolves to on its default branch.
pub(crate) fn repo_config(ctx: &Ctx<'_>, repo: &str) -> Result<Value, Failure> {
    let spec = get_repo(ctx, repo)?;
    let default = ob_git::default_branch(&ctx.env.root, &spec, GIT_LIMIT)
        .map_err(|fault| Failure::say(fault.to_string()))?;

    committed_config(ctx, &spec, &default)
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
                "branch {plain} already exists and no workspace holds {}. branch.unique is never, so pass --unique for a new branch",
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
            "branch {stamped} already exists. Try again in a minute"
        )));
    }

    if held.is_none() && probe.exists(&plain) {
        log(
            ctx,
            &format!(
                "branch {plain} exists and no workspace holds it, so starting {stamped}. To continue it, run: overbridge checkout {} {plain}",
                spec.name
            ),
        );
    }

    Ok(stamped)
}

/// Moves `ws`'s claim on `repo` from `claim` to the item's `branch`, in place.
///
/// A task branch is the base: commits and uncommitted changes carry over, and it is deleted if the item branch
/// holds all it had (else `git branch -d` refuses and it is kept). Any other claim must be clean, since the
/// item's branch starts from the default branch.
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
                "{ws}/{repo} has uncommitted changes or unpushed commits{on}. Commit and push them, or run without --here"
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
            log(
                ctx,
                &format!("kept {name} because it has commits not on {branch}"),
            );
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

/// `open_workspace`'s request. `agent` applies to a new workspace.
#[derive(Clone, Copy)]
struct Opened<'open> {
    name: Name<'open>,
    repo: &'open str,
    branch: &'open str,
    prompts: Prompts<'open>,
    agent: Option<&'open str>,
    layers: Option<stack::Layers<'open>>,
    /// What the workspace is for.
    topic: &'open str,
    /// Whether a claimed branch other than `branch` is still this work.
    same: &'open dyn Fn(&str) -> bool,
    /// Whether `branch` is named after the workspace (`task/<name>`), so it follows the name picked.
    task: bool,
    /// Whether the agent's run starts with planning, a spike or design, for `agent-roles.planning`.
    planning: bool,
    /// The branch of origin `branch` is cut from, instead of the default.
    base: Option<&'open str>,
    local_dir: bool,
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

/// `name` if its workspace is for `topic`, else an unused name, so an unrelated workspace does not lend its agent.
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

/// A live workspace that already has `at`'s claim (joined), else a new one under a name no workspace or branch has had.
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
            let made =
                create_workspace(ctx, &name, &repos, at.agent, Origin::Fresh(Some(at.topic)));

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

/// Refuses a start that could bring up no agent, before it claims anything.
fn require_session(ctx: &Ctx<'_>) -> Result<(), Failure> {
    if can_open(ctx) {
        return Ok(());
    }

    Err(Failure::say(
        "no server to start its agent on. Start it with `overbridge serve`",
    ))
}

/// Marks a new workspace's run, or forgets an earlier one's record under the same name.
fn record_planning(ctx: &mut Ctx<'_>, ws: &str, planning: bool) {
    let meta = ctx.env.meta();

    if !planning {
        ob_fs::planning::clear(&meta, ws);

        return;
    }

    if let Err(fault) = ob_fs::planning::write(&meta, ws, &ob_fs::planning::Planning::default()) {
        log(ctx, &format!("warning: {fault}"));
    }
}

fn new_only(ws: &str) -> String {
    format!("{ws} already exists. --local-dir applies only to a new workspace")
}

fn record_local_dir(ctx: &mut Ctx<'_>, ws: &str) -> Result<(), Failure> {
    with_state(ctx, |_ctx, state| {
        let record = state
            .get_mut("workspaces")
            .and_then(|all| all.get_mut(ws))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Failure::say(format!("{ws} has no record")))?;
        record.insert("localDir".to_owned(), Value::Bool(true));

        Ok(())
    })
}

/// Creates a workspace holding `repo` on `branch` and starts its agent, or starts the agent of the one already claiming it.
fn open_workspace(ctx: &mut Ctx<'_>, at: &Opened<'_>) -> Result<(), Failure> {
    let Opened {
        repo,
        prompts,
        agent,
        layers,
        ..
    } = *at;
    require_session(ctx)?;
    let (name, branch, existing) = claim_name(ctx, at)?;
    let (name, branch) = (name.as_str(), branch.as_str());

    if let Some(held) = existing {
        if at.local_dir {
            return Err(Failure::say(new_only(name)));
        }
        log(ctx, &format!("{name} already exists"));
        let runs = agent_of(&held)?;

        if let Some(asked) = agent.filter(|asked| *asked != runs) {
            log(
                ctx,
                &format!("{name} runs {runs}. --agent {asked} applies only to a new workspace"),
            );
        }

        show_tab(ctx, name, prompts.prompt, prompts.default)?;
        drop(writeln!(ctx.out, "{name}"));

        return Ok(());
    }
    let base = at.base.map(|base| format!("origin/{base}"));
    let claimed = checkout(
        ctx,
        (name, repo),
        branch,
        &Options {
            base: base.as_deref(),
            fetch: false,
            ..Options::plain()
        },
    )
    .and_then(|()| layers.map_or(Ok(()), |built| stack::build(ctx, (name, repo), &built)));

    if let Err(fault) = claimed {
        // a refused claim must not leave an empty workspace behind
        let mut io = RemoveIo {
            err: &mut *ctx.err,
            var: ctx.var,
            obd: ctx.obd.map(|api| -> &dyn crate::SessionApi { api }),
        };

        match remove_workspace(ctx.env, name, true, &mut io) {
            Ok(()) => drop(names::forget(&ctx.env.meta(), name)),
            Err(why) => log(ctx, &format!("warning: {why}")),
        }

        return Err(fault);
    }
    if at.local_dir {
        // before the scaffold, which writes the matching permissions
        record_local_dir(ctx, name)?;
    }
    scaffold(ctx, name)?;
    record_planning(ctx, name, at.planning);
    require_tab(
        ctx,
        &Opening {
            ws: name,
            prompt: prompts.prompt.or(prompts.default),
            resume: false,
            role: LaunchRole::Implementer,
        },
    )?;
    drop(writeln!(ctx.out, "{name}"));

    Ok(())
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

    if let Some(ws) = bound
        .as_deref()
        .filter(|_| flags.local_dir && claim.is_some())
    {
        return Err(Failure::say(new_only(ws)));
    }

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
                log(ctx, &format!("{ws} already has its agent. Prompt not sent"));
            }
            drop(writeln!(ctx.out, "{ws}"));

            return Ok(());
        }
    }
    let id_of = |found: &str| item.names.id_from_branch(found).unwrap_or_default();

    // a re-bind opens no tab, so the plugin check waits until the target is known
    if let Some(holder) = workspace_of(&state, (repo, &branch), ctx.now_ms, &id_of) {
        if flags.local_dir {
            return Err(Failure::say(new_only(&holder)));
        }
        let agent = agent_for(ctx, &holder, flags.agent)?;

        require_plugins(ctx, &agent)?;
        require_session(ctx)?;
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
            layers: None,
            topic: &item_topic(repo, id),
            same: &|held| item.names.id_from_branch(held).unwrap_or_default() == id,
            task: false,
            planning: true,
            base: flags.base,
            local_dir: flags.local_dir,
        },
    )
}

/// Which flags make this start a mistake.
fn refuse(parsed: &Parsed, under_agent: impl FnOnce() -> bool) -> Result<(), Failure> {
    check_agent(parsed.value("agent"))?;

    let single = !parsed.flag("many") && !parsed.flag("stack") && parsed.value("task").is_none();

    if parsed.flag("local-dir") {
        if parsed.flag("many") || parsed.flag("stack") || parsed.flag("fix-main") {
            return Err(Failure::say(
                "--local-dir only goes with one item or a --task",
            ));
        }

        if under_agent() {
            return Err(Failure::say(
                "--local-dir needs the user's approval: ask with `overbridge request --why <reason> -- overbridge start ... --local-dir`",
            ));
        }
    }

    if parsed.value("base").is_some() && !single {
        return Err(Failure::say("--base only goes with one item"));
    }

    if parsed.value("name").is_some() && !parsed.flag("stack") && !parsed.flag("many") {
        return Err(Failure::say("--name only goes with --stack"));
    }

    Ok(())
}

const FIX_MAIN_USAGE: &str = "usage: overbridge start <repo> --fix-main [--agent claude]";

const TASK_USAGE: &str = "usage: overbridge start <repo> --task <slug> --prompt <text>";

/// `start --task`: workspace `slug` holds `repo` on a new claimed `task/<slug>` branch; its agent starts with `prompt`.
fn start_task(
    ctx: &mut Ctx<'_>,
    (repo, slug): (&str, &str),
    (prompt, planning): (&str, bool),
    flags: &Flags<'_>,
    same: &dyn Fn(&str) -> bool,
) -> Result<(), Failure> {
    if !valid_name(slug) {
        return Err(Failure::say(format!(
            "invalid task name '{slug}': use letters, digits, '.', '_' and '-'"
        )));
    }

    if prompt.trim().is_empty() {
        return Err(Failure::say(
            "a task needs --prompt. Say what the workspace's Claude should do",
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
            layers: None,
            topic: &format!("task:{repo}:{slug}"),
            same,
            task: true,
            planning,
            base: None,
            local_dir: flags.local_dir,
        },
    )
}

/// The topic of a workspace started for item `id` of `repo`.
fn item_topic(repo: &str, id: &str) -> String {
    format!("item:{repo}:{id}")
}

/// `start <repo> --fix-main`: no id, prompt or other mode.
fn start_fix_main(ctx: &mut Ctx<'_>, parsed: &Parsed) -> Result<(), Failure> {
    let [repo] = parsed.positionals.as_slice() else {
        return Err(Failure::say(FIX_MAIN_USAGE));
    };

    if ["many", "stack", "here", "unique"]
        .into_iter()
        .any(|flag| parsed.flag(flag))
        || [
            "task",
            "prompt",
            "base",
            "name",
            "jobs",
            "wait-seconds",
            "stagger-seconds",
        ]
        .into_iter()
        .any(|name| parsed.value(name).is_some())
    {
        return Err(Failure::say(FIX_MAIN_USAGE));
    }
    let stored = read_json::<Value>(&ctx.env.meta().join("main-ci.json"))
        .ok()
        .flatten();
    let prompt = fix_main::prompt(stored.as_ref(), repo, ctx.now_ms).map_err(Failure::say)?;

    start_task(
        ctx,
        (repo, &fix_main::slug(repo)),
        (&prompt, false),
        &Flags {
            prompt: Some(&prompt),
            here: false,
            unique: false,
            agent: parsed.value("agent"),
            base: None,
            local_dir: false,
        },
        // whatever it has checked out by now, this is still the repo's one fix workspace
        &|_| true,
    )
}

/// `start <repo> <id>... --many`: no other mode, and at least one id.
fn start_many(ctx: &mut Ctx<'_>, parsed: &Parsed) -> Result<(), Failure> {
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
            jobs: parsed.value("jobs"),
            wait_seconds: parsed.value("wait-seconds"),
            stagger_seconds: parsed.value("stagger-seconds"),
        },
    )
}

/// `start <repo> <id1> <id2>... --stack`: at least two ids, no other mode.
fn start_stack(ctx: &mut Ctx<'_>, parsed: &Parsed) -> Result<(), Failure> {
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
        },
    )
}

/// `overbridge start`. There is no fallback, so an unreadable state file is reported here.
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
            "base",
        ],
        &["stack", "here", "many", "unique", "fix-main", "local-dir"],
    )?;

    refuse(&parsed, ob_proc::under_agent)?;
    if parsed.flag("fix-main") {
        return start_fix_main(ctx, &parsed);
    }

    if parsed.flag("many") {
        return start_many(ctx, &parsed);
    }

    if parsed.flag("stack") {
        return start_stack(ctx, &parsed);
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
            (prompt, true),
            &Flags {
                prompt: Some(prompt),
                here: false,
                unique: false,
                agent: parsed.value("agent"),
                base: None,
                local_dir: parsed.flag("local-dir"),
            },
            &|held| held.starts_with(TASK_PREFIX),
        );
    }
    let [repo, id] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };

    start(
        ctx,
        (repo, id),
        &Flags {
            prompt: parsed.value("prompt"),
            here: parsed.flag("here"),
            unique: parsed.flag("unique"),
            agent: parsed.value("agent"),
            base: parsed.value("base"),
            local_dir: parsed.flag("local-dir"),
        },
    )
}

#[cfg(test)]
mod local_dir_tests {
    use super::*;

    #[rstest::rstest]
    #[case::user(&["app", "5", "--local-dir"], false, true)]
    #[case::agent(&["app", "5", "--local-dir"], true, false)]
    #[case::agent_without_the_flag(&["app", "5"], true, true)]
    #[case::user_many(&["app", "5", "6", "--many", "--local-dir"], false, false)]
    fn local_dir_is_the_users_and_for_one_workspace(
        #[case] words: &[&str],
        #[case] agent: bool,
        #[case] allowed: bool,
    ) -> Result<(), Failure> {
        let parsed = parse(words, &[], &["many", "local-dir"])?;

        assert_eq!(refuse(&parsed, || agent).is_ok(), allowed);

        Ok(())
    }
}
