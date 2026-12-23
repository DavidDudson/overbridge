//! `overbridge new <name> [-r repo]... [--agent claude]`: an empty workspace, its trust, files and worktrees, then its
//! background tab (`createWorkspace` in `src/commands.ts`).

use ob_ws::LaunchRole;
use std::path::Path;

use ob_mux::TabFocus;
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::add::{add_repo, get_repo, scaffold};
use crate::args::parse_strict_short;
use crate::failure::Failure;
use crate::names;
use crate::opening::{Opening, require_tab};
use crate::state::{read_state_value, read_workspace, with_state, workspaces_of};

const USAGE: &str = "usage: overbridge new <name> [-r repo]... [--agent claude] (name it for its work item, e.g. ENG-123 or gh-app-12)";

/// The agents a workspace can run.
pub(crate) const AGENTS: [&str; 1] = ["claude"];

/// Whether `name` is a workspace name: `NAME_RE` of `src/paths.ts`.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut letters = name.chars();

    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && letters.all(|rest| rest.is_ascii_alphanumeric() || matches!(rest, '.' | '_' | '-'))
}

pub(crate) use ob_launch::{claude_config, non_empty};

/// The agent the root config runs for a new workspace.
fn default_agent(ctx: &Ctx<'_>) -> Result<String, Failure> {
    let layers = ob_cli::load_root_layers(&ctx.env.root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;

    Ok(layers
        .to_json()
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or("claude")
        .to_owned())
}

/// Print what a trust change warned about, then fail with what it refused.
pub(crate) fn trusted<Fault: std::fmt::Display>(
    ctx: &mut Ctx<'_>,
    change: impl FnOnce(&dyn Fn(&str)) -> Result<(), Fault>,
) -> Result<(), Failure> {
    ob_launch::trusted(&mut *ctx.err, change)
}

/// What creating a workspace that exists says.
pub(crate) fn already_exists(name: &str) -> String {
    format!("workspace '{name}' already exists")
}

/// Why a workspace is being created.
#[derive(Clone, Copy)]
pub(crate) enum Origin<'topic> {
    /// New work, under a name no workspace and no branch has had; `topic` says what it is for, when it is for something.
    Fresh(Option<&'topic str>),
    /// The watch bringing back the removed workspace its standing entry names.
    Revive,
}

/// Create workspace `name` holding a worktree of each of `repos`, running `agent` (else the root config's default), with
/// zero-comments mode as `zero_comments` says (unset follows each repo's config).
pub(crate) fn create_workspace(
    ctx: &mut Ctx<'_>,
    name: &str,
    repos: &[String],
    agent: Option<&str>,
    (zero_comments, origin): (Option<bool>, Origin<'_>),
) -> Result<(), Failure> {
    let agent = match agent {
        Some(kind) => kind.to_owned(),
        None => default_agent(ctx)?,
    };
    let known = match read_state_value(ctx)? {
        None => false,
        Some(state) => state
            .get("workspaces")
            .and_then(Value::as_object)
            .ok_or_else(|| Failure::say("state.json: \"workspaces\" is not an object"))?
            .contains_key(name),
    };

    if !valid_name(name) {
        return Err(Failure::say(format!("invalid workspace name '{name}'")));
    }
    let folder = ctx.env.root.join(name);

    if known || folder.exists() || matches!(origin, Origin::Fresh(_)) && names::is_taken(ctx, name)?
    {
        return Err(Failure::say(already_exists(name)));
    }

    for repo in repos {
        get_repo(ctx, repo)?;
    }
    drop(std::fs::remove_file(
        ctx.env.meta().join("propose").join(format!("{name}.json")),
    ));
    let root = ctx.env.root.clone();
    let config = claude_config(ctx.var);

    let created = i64::try_from(ctx.now_ms)
        .ok()
        .and_then(ob_cli::prlist_rows::iso)
        .ok_or_else(|| Failure::say("the clock is outside the range of timestamps"))?;

    std::fs::create_dir_all(&root).map_err(|fault| Failure::say(fault.to_string()))?;
    // the claim: the name is checked, the folder made (exclusively) and the record written in one state change, so of
    // two creates of one name only the first goes on
    with_state(ctx, |ctx, state| {
        let taken = Failure::say(already_exists(name));

        if workspaces_of(state)?.contains_key(name) {
            return Err(taken);
        }
        let meta = ctx.env.meta();
        let fail = |fault: std::io::Error| Failure::say(fault.to_string());

        // again under the state lock: another create may have had the name since it was checked
        if matches!(origin, Origin::Fresh(_)) && names::used_before(&meta, name).map_err(fail)? {
            return Err(Failure::say(already_exists(name)));
        }
        std::fs::DirBuilder::new()
            .create(&folder)
            .map_err(|fault| {
                if fault.kind() == std::io::ErrorKind::AlreadyExists {
                    taken
                } else {
                    Failure::say(fault.to_string())
                }
            })?;

        if let Err(fault) = names::remember(&meta, name) {
            drop(std::fs::remove_dir(&folder));

            return Err(fail(fault));
        }
        let mut record = Map::new();
        record.insert("created".to_owned(), json!(created));
        record.insert("repos".to_owned(), json!({}));

        if agent != "claude" {
            record.insert("agent".to_owned(), json!(agent));
        }

        if let Origin::Fresh(Some(topic)) = origin {
            record.insert("topic".to_owned(), json!(topic));
        }

        if let Some(flag) = zero_comments {
            record.insert("zeroComments".to_owned(), json!(flag));
        }
        state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Failure::say("state.json: \"workspaces\" is not an object"))?
            .insert(name.to_owned(), Value::Object(record));

        Ok(())
    })?;
    let finished = finish_claimed(ctx, name, repos, (&config, &root, &folder));

    if finished.is_err() {
        // a workspace that did not get built is not left claimed
        drop(with_state(ctx, |_ctx, state| {
            if let Some(held) = state.get_mut("workspaces").and_then(Value::as_object_mut) {
                held.remove(name);
            }

            Ok(())
        }));
        drop(std::fs::remove_dir_all(&folder));

        if matches!(origin, Origin::Fresh(_)) {
            drop(names::forget(&ctx.env.meta(), name));
        }
    }

    finished
}

/// Trust, scaffold and fill the workspace `create_workspace` has claimed.
fn finish_claimed(
    ctx: &mut Ctx<'_>,
    name: &str,
    repos: &[String],
    (config, root, folder): (&Path, &Path, &Path),
) -> Result<(), Failure> {
    trusted(ctx, |warn| ob_ws::claude_trust(config, root, folder, warn))?;

    scaffold(ctx, name)?;

    for repo in repos {
        add_repo(ctx, repo, Some(name))?;
    }

    Ok(())
}

/// `--agent` must name an agent a workspace can run.
pub(crate) fn check_agent(agent: Option<&str>) -> Result<(), Failure> {
    if let Some(kind) = agent.filter(|kind| !AGENTS.contains(kind)) {
        return Err(Failure::say(format!(
            "--agent: unknown agent {kind:?}; use one of {}",
            AGENTS.join(", ")
        )));
    }

    Ok(())
}

/// `overbridge new`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse_strict_short(words, &[("repo", Some('r')), ("agent", None)], &[])?;
    let agent = parsed.value("agent");

    check_agent(agent)?;
    let Some(name) = parsed.positionals.first().filter(|text| !text.is_empty()) else {
        return Err(Failure::say(USAGE));
    };

    create_workspace(
        ctx,
        name,
        parsed.all("repo"),
        agent,
        (None, Origin::Fresh(None)),
    )?;
    let record = read_workspace(ctx, name)?;

    require_tab(
        ctx,
        &Opening {
            ws: name,
            record: &record,
            prompt: None,
            resume: false,
            focus: TabFocus::Background,
            role: LaunchRole::Implementer,
        },
    )?;
    drop(writeln!(ctx.out, "{name}"));

    Ok(())
}
