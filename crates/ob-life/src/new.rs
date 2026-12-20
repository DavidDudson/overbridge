//! `overbridge new <name> [-r repo]... [--agent claude|agy]`: an empty workspace, its trust, files and worktrees, then its
//! background tab (`createWorkspace` in `src/commands.ts`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use ob_mux::TabFocus;
use serde_json::{Map, Value, json};

use crate::Ctx;
use crate::add::{add_repo, get_repo, scaffold};
use crate::args::parse_strict_short;
use crate::failure::Failure;
use crate::opening::{Opening, require_tab};
use crate::state::{read_state_value, read_workspace, with_state, workspaces_of};

const USAGE: &str = "usage: overbridge new <name> [-r repo]... [--agent claude|agy] (name it for its work item, e.g. ENG-123 or gh-app-12)";

/// The agents a workspace can run.
pub(crate) const AGENTS: [&str; 2] = ["claude", "agy"];

/// `agyTrust`'s settings file when `OVERBRIDGE_AGY_SETTINGS` does not name one, under the home folder.
const AGY_SETTINGS: [&str; 3] = [".gemini", "antigravity-cli", "settings.json"];

/// Whether `name` is a workspace name: `NAME_RE` of `src/paths.ts`.
pub(crate) fn valid_name(name: &str) -> bool {
    let mut letters = name.chars();

    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && letters.all(|rest| rest.is_ascii_alphanumeric() || matches!(rest, '.' | '_' | '-'))
}

pub(crate) fn non_empty(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    var(name).filter(|text| !text.is_empty())
}

/// Claude's global config: `.claude.json` in `CLAUDE_CONFIG_DIR`, else the home folder.
pub(crate) fn claude_config(var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let base = non_empty(var, "CLAUDE_CONFIG_DIR")
        .or_else(|| non_empty(var, "HOME"))
        .unwrap_or_default();

    Path::new(&base).join(".claude.json")
}

/// agy's user settings: `OVERBRIDGE_AGY_SETTINGS`, else the file under the home folder.
pub(crate) fn agy_settings(var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    non_empty(var, "OVERBRIDGE_AGY_SETTINGS").map_or_else(
        || {
            AGY_SETTINGS.iter().fold(
                PathBuf::from(non_empty(var, "HOME").unwrap_or_default()),
                |path, part| path.join(part),
            )
        },
        PathBuf::from,
    )
}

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
    let warned = RefCell::new(Vec::new());
    let done = change(&|text| warned.borrow_mut().push(text.to_owned()));

    for line in warned.take() {
        drop(writeln!(ctx.err, "{line}"));
    }

    done.map_err(|fault| Failure::say(fault.to_string()))
}

/// What creating a workspace that exists says.
pub(crate) fn already_exists(name: &str) -> String {
    format!("workspace '{name}' already exists")
}

/// Create workspace `name` holding a worktree of each of `repos`, running `agent` (else the root config's default), with
/// zero-comments mode as `zero_comments` says (unset follows each repo's config).
pub(crate) fn create_workspace(
    ctx: &mut Ctx<'_>,
    name: &str,
    repos: &[String],
    agent: Option<&str>,
    zero_comments: Option<bool>,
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

    if known || folder.exists() {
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
    with_state(ctx, |_ctx, state| {
        let taken = Failure::say(already_exists(name));

        if workspaces_of(state)?.contains_key(name) {
            return Err(taken);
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
        let mut record = Map::new();
        record.insert("created".to_owned(), json!(created));
        record.insert("repos".to_owned(), json!({}));

        if agent != "claude" {
            record.insert("agent".to_owned(), json!(agent));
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
    let finished = finish_claimed(ctx, name, repos, &agent, (&config, &root, &folder));

    if finished.is_err() {
        // a workspace that did not get built is not left claimed
        drop(with_state(ctx, |_ctx, state| {
            if let Some(held) = state.get_mut("workspaces").and_then(Value::as_object_mut) {
                held.remove(name);
            }

            Ok(())
        }));
        drop(std::fs::remove_dir_all(&folder));
    }

    finished
}

/// Trust, scaffold and fill the workspace `create_workspace` has claimed.
fn finish_claimed(
    ctx: &mut Ctx<'_>,
    name: &str,
    repos: &[String],
    agent: &str,
    (config, root, folder): (&Path, &Path, &Path),
) -> Result<(), Failure> {
    trusted(ctx, |warn| ob_ws::claude_trust(config, root, folder, warn))?;

    if agent == "agy" {
        let settings = agy_settings(ctx.var);

        trusted(ctx, |warn| ob_ws::agy_trust(&settings, root, folder, warn))?;
    }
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

    create_workspace(ctx, name, parsed.all("repo"), agent, None)?;
    let record = read_workspace(ctx, name)?;

    require_tab(
        ctx,
        &Opening {
            ws: name,
            record: &record,
            prompt: None,
            resume: false,
            focus: TabFocus::Background,
        },
    )?;
    drop(writeln!(ctx.out, "{name}"));

    Ok(())
}
