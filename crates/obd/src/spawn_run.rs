//! `GET /ws/<ws>/spawn/agent` answered in obd.
//!
//! The spec is what `ob_launch::spawn_spec` builds, run on a blocking thread under a limit (30 s):
//! building it prepares the launch as obd does for a hosted agent (the `@root` and `@explore` tabs
//! too, which need no workspace). 400 `bad workspace name` for a name that does not decode, 404 `no
//! workspace <ws>` for one the state does not hold, 500 `{error}` for a damaged state, 502 `{error}`
//! when the build fails.

use ob_proto::state_view::{StateError, Workspaces};
use std::borrow::Cow;
use std::path::Path;
use std::time::Duration;

use ob_env::Env;
use ob_ws::LaunchRole;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::files::meta_dir;
use crate::handler::Reply;

const PREFIX: &str = "/ws/";
const SUFFIX: &str = "/spawn/agent";

/// How long the launch may take to prepare.
const CHILD_LIMIT: Duration = Duration::from_secs(30);

/// The percent-encoded workspace of `/ws/<ws>/spawn/agent`; none for any other path.
#[must_use]
pub(crate) fn named(path: &str) -> Option<&str> {
    let ws = path.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;

    (!ws.is_empty() && !ws.contains('/')).then_some(ws)
}

/// Percent-decoding as `decodeURIComponent`; none for a bad escape or text that is not UTF-8.
pub(crate) fn decode(text: &str) -> Option<String> {
    // the crate passes a bad escape through, so refuse it first
    let well_formed = text.split('%').skip(1).all(|tail| {
        tail.as_bytes()
            .get(..2)
            .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
    });

    well_formed
        .then(|| percent_decode_str(text).decode_utf8().ok())
        .flatten()
        .map(Cow::into_owned)
}

/// `NAME_RE`: `/^[A-Za-z0-9][A-Za-z0-9._-]*$/`.
pub(crate) fn is_name(text: &str) -> bool {
    let mut chars = text.chars();

    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | '-'))
}

/// The orchestration tabs whose session the GUI can host: the orchestrator's Claude and the explore pane. Their names start with `@`,
/// which `NAME_RE` rejects, and no workspace holds them.
fn is_orchestration_tab(name: &str) -> bool {
    matches!(name, "@root" | "@explore")
}

/// Whether `state.json` holds workspace `ws`.
///
/// # Errors
/// The state is damaged.
pub(crate) fn exists(root: &Path, ws: &str) -> Result<bool, StateError> {
    let Some(state) = crate::state_read::value(&meta_dir(root))? else {
        return Ok(false);
    };

    Ok(Workspaces::of(&state)?.record(ws)?.is_some())
}

/// The answer for a workspace that is not there, or a state that cannot say.
pub(crate) fn missing(root: &Path, ws: &str) -> Option<(u16, String)> {
    match exists(root, ws) {
        Ok(true) => None,
        Ok(false) => Some((404, format!("no workspace {ws}"))),
        Err(error) => Some((500, error.to_string())),
    }
}

/// Why a spec was not built.
#[derive(Debug, thiserror::Error)]
enum SpecError {
    #[error("{0}")]
    Launch(ob_launch::Failure),
    #[error("spawn spec of {ws} timed out after {secs} s")]
    Late { ws: String, secs: u64 },
    #[error("spawn spec of {ws} could not finish: {why}")]
    Lost { ws: String, why: String },
}

/// Run `run` on a launch site over the env the daemon runs in (plus the root and caller a child would have been given).
fn on_site<Out>(
    root: &Path,
    run: impl FnOnce(&mut ob_launch::Site<'_>, &ob_launch::Vars) -> Result<Out, ob_launch::Failure>,
) -> Result<Out, ob_launch::Failure> {
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
        vocabulary: crate::providers::PROVIDERS.vocabulary(),
    };
    let own = crate::export_run::ob_program()
        .to_string_lossy()
        .into_owned();
    let var = |name: &str| match name {
        "OVERBRIDGE_ROOT" => Some(root.display().to_string()),
        "OVERBRIDGE_CALLER" => Some("daemon".to_owned()),
        "OVERBRIDGE_SELF" => std::env::var(name).ok().or_else(|| Some(own.clone())),
        _ => std::env::var(name).ok(),
    };
    let mut process = ob_launch::process_env();

    process.insert("OVERBRIDGE_ROOT".to_owned(), root.display().to_string());
    process.insert("OVERBRIDGE_CALLER".to_owned(), "daemon".to_owned());
    let mut warnings = Vec::new();
    let mut site = ob_launch::Site {
        providers: crate::providers::PROVIDERS,
        env: &env,
        var: &var,
        err: &mut warnings,
    };

    let out = run(&mut site, &process);
    for line in String::from_utf8_lossy(&warnings).lines() {
        tracing::warn!(line, "launch warning");
    }

    out
}

/// The spec of `ws`.
fn build(root: &Path, ws: &str) -> Result<Value, SpecError> {
    on_site(root, |site, process| {
        ob_launch::spawn_spec(site, ws, process)
    })
    .map_err(SpecError::Launch)
}

/// The launch of a workspace's message-stream agent under `root`, read at each start.
pub(crate) fn chat_launcher(root: &Path) -> crate::chat_run::Launch {
    let root = root.to_path_buf();

    std::sync::Arc::new(move |ws: &str, fresh: bool| {
        let built = on_site(&root, |site, process| {
            ob_launch::chat_spec(site, ws, fresh, process)
        });
        if built.is_ok() {
            crate::mods_view::record_start(&root, ws);
        }

        built
    })
}

/// Reads a workspace's launch settings under `root` again, for a relaunch of its hosted agent.
#[must_use]
pub fn rebuilder(root: &Path) -> crate::session_run::Rebuild {
    let root = root.to_path_buf();

    std::sync::Arc::new(move |ws: &str, role| {
        on_site(&root, |site, process| {
            ob_launch::supervised(site, (ws, role), process)
        })
    })
}

/// Run `build` for `ws` on a blocking thread under the limit.
async fn limited<Out: Send + 'static>(
    ws: &str,
    build: impl FnOnce() -> Result<Out, SpecError> + Send + 'static,
) -> Result<Out, SpecError> {
    let task = tokio::task::spawn_blocking(build);

    tokio::time::timeout(CHILD_LIMIT, task)
        .await
        .map_err(|_late| SpecError::Late {
            ws: ws.to_owned(),
            secs: CHILD_LIMIT.as_secs(),
        })?
        .map_err(|err| SpecError::Lost {
            ws: ws.to_owned(),
            why: err.to_string(),
        })?
}

/// The name `encoded` stands for, or the answer for one that has no launch.
fn asked(root: &Path, encoded: &str) -> Result<String, Reply> {
    let Some(ws) = decode(encoded) else {
        return Err(Reply::json(400, &json!({ "error": "bad workspace name" })));
    };

    if !is_orchestration_tab(&ws) {
        let refused = if is_name(&ws) {
            missing(root, &ws)
        } else {
            Some((404, format!("no workspace {ws}")))
        };
        if let Some((status, why)) = refused {
            return Err(Reply::json(status, &json!({ "error": why })));
        }
    }

    Ok(ws)
}

fn unbuilt(why: &SpecError) -> Reply {
    Reply::json(502, &json!({ "error": why.to_string() }))
}

/// Answer one `GET /ws/<ws>/spawn/agent` for the encoded name `encoded` (what `named` gave).
pub(crate) async fn answer(root: &Path, encoded: &str) -> Reply {
    let ws = match asked(root, encoded) {
        Ok(ws) => ws,
        Err(reply) => return reply,
    };
    let (dir, name) = (root.to_path_buf(), ws.clone());

    match limited(&ws, move || build(&dir, &name)).await {
        Ok(found) => Reply::json(200, &found),
        Err(why) => unbuilt(&why),
    }
}

/// The supervised first start of the workspace agent `encoded` names.
pub(crate) async fn supervised_start(
    root: &Path,
    encoded: &str,
    role: LaunchRole,
) -> Result<ob_launch::SupervisedStart, Reply> {
    let ws = asked(root, encoded)?;
    let (dir, name) = (root.to_path_buf(), ws.clone());

    limited(&ws, move || {
        on_site(&dir, |site, process| {
            ob_launch::supervised_start(site, (&name, role), process)
        })
        .map_err(SpecError::Launch)
    })
    .await
    .map_err(|why| unbuilt(&why))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_agent_spawn_path_names_a_workspace() {
        assert_eq!(
            [
                named("/ws/w1/spawn/agent"),
                named("/ws/a%20b/spawn/agent"),
                named("/ws//spawn/agent"),
                named("/ws/a/b/spawn/agent"),
                named("/ws/w1/spawn/other"),
                named("/view/w1"),
            ],
            [Some("w1"), Some("a%20b"), None, None, None, None]
        );
    }

    #[test]
    fn names_decode_and_validate() {
        assert_eq!(
            [
                decode("w%2D1"),
                decode("%zz"),
                decode("%E0%A4%A"),
                decode("w1")
            ],
            [Some("w-1".to_owned()), None, None, Some("w1".to_owned())]
        );
        assert_eq!(
            [
                decode("%%41"),
                decode("%4"),
                decode("%+1"),
                decode("%ff"),
                decode("a+b%2fc"),
            ],
            [None, None, None, None, Some("a+b/c".to_owned())]
        );
        assert_eq!(
            [is_name("w-1.x"), is_name("-w"), is_name("a b"), is_name("")],
            [true, false, false, false]
        );
    }

    fn root_with_state(state: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), state).expect("state");

        dir
    }

    #[tokio::test]
    async fn the_explore_tab_gets_a_spec_with_no_workspace() {
        let dir = root_with_state(r#"{"version":1,"workspaces":{}}"#);
        let explore = answer(dir.path(), "%40explore").await;
        let other = answer(dir.path(), "%40work").await;

        assert_eq!(
            [(explore.status, explore.body), (other.status, other.body)],
            [
                (
                    200,
                    format!(
                        r#"{{"argv":["overbridge","explore"],"env":{{}},"cwd":{:?}}}"#,
                        dir.path()
                    )
                ),
                (404, r#"{"error":"no workspace @work"}"#.to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn a_bad_name_is_a_400_a_missing_workspace_a_404_and_a_broken_one_a_502() {
        let dir = root_with_state(r#"{"version":1,"workspaces":{"w1":{}}}"#);
        let missing = answer(dir.path(), "w9").await;
        let bad = answer(dir.path(), "%zz").await;
        let broken = answer(dir.path(), "w1").await;

        assert_eq!(
            [
                (missing.status, missing.body),
                (bad.status, bad.body),
                (broken.status, broken.body),
            ],
            [
                (404, r#"{"error":"no workspace w9"}"#.to_owned()),
                (400, r#"{"error":"bad workspace name"}"#.to_owned()),
                (502, r#"{"error":"state record has no repos"}"#.to_owned()),
            ]
        );
    }

    #[rstest::rstest]
    #[case::no_workspaces(r#"{"version":1}"#, "workspaces is missing")]
    #[case::null_record(r#"{"workspaces":{"w1":null}}"#, "workspaces.w1 is null")]
    #[tokio::test]
    async fn a_damaged_state_is_a_500_not_a_missing_workspace(
        #[case] state: &str,
        #[case] why: &str,
    ) {
        let dir = root_with_state(state);
        let reply = answer(dir.path(), "w1").await;

        assert_eq!(
            (reply.status, reply.body),
            (
                500,
                format!(r#"{{"error":"state.json: {why}, not a mapping"}}"#)
            )
        );
    }
}
