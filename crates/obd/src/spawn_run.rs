//! `GET /ws/<ws>/spawn/agent` answered in obd (port of `spawnRoute` in `src/server.ts`).
//!
//! The spec is what `overbridge agent-spawn-spec <ws>` prints, run as a bounded child (30 s): building it prepares the launch exactly as
//! the tmux pane does (the `@root` and `@explore` tabs too, which need no workspace), and that code lives in `ob` (`agent-spawn-spec`, served by `ob-life`). 400 `bad workspace name` for a name that does
//! not decode, 404 `no workspace <ws>` for one the state does not hold, 502 `{error}` when the child fails.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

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
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();

    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);

            continue;
        }
        let high = char::from(rest.next()?).to_digit(16)?;
        let low = char::from(rest.next()?).to_digit(16)?;

        bytes.push(u8::try_from(high.saturating_mul(16).saturating_add(low)).ok()?);
    }

    String::from_utf8(bytes).ok()
}

/// `NAME_RE`: `/^[A-Za-z0-9][A-Za-z0-9._-]*$/`.
fn is_name(text: &str) -> bool {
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

fn exists(root: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta_dir(root).join("state.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|state| {
            state
                .get("workspaces")
                .and_then(|all| all.get(ws))
                .is_some()
        })
}

async fn spec(root: &Path, program: &OsString, ws: &str) -> Result<Value, String> {
    let mut cmd = tokio::process::Command::new(program);

    cmd.args(["agent-spawn-spec", ws])
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_CALLER", "daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let child = cmd
        .spawn()
        .map_err(|err| format!("could not start {}: {err}", program.to_string_lossy()))?;
    let out = tokio::time::timeout(CHILD_LIMIT, child.wait_with_output())
        .await
        .map_err(|_late| {
            format!(
                "spawn spec of {ws} timed out after {} s",
                CHILD_LIMIT.as_secs()
            )
        })?
        .map_err(|err| format!("spawn spec of {ws} could not finish: {err}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);

        return Err(stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map_or_else(
                || format!("spawn spec failed: {}", out.status),
                str::to_owned,
            ));
    }

    serde_json::from_slice(&out.stdout).map_err(|err| format!("spawn spec of {ws}: {err}"))
}

/// Answer one `GET /ws/<ws>/spawn/agent` for the encoded name `encoded` (what `named` gave).
pub(crate) async fn answer(root: &Path, program: &OsString, encoded: &str) -> Reply {
    let Some(ws) = decode(encoded) else {
        return Reply::json(400, &json!({ "error": "bad workspace name" }));
    };

    if !is_orchestration_tab(&ws) && (!is_name(&ws) || !exists(root, &ws)) {
        return Reply::json(404, &json!({ "error": format!("no workspace {ws}") }));
    }

    match spec(root, program, &ws).await {
        Ok(found) => Reply::json(200, &found),
        Err(why) => Reply::json(502, &json!({ "error": why })),
    }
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
            [is_name("w-1.x"), is_name("-w"), is_name("a b"), is_name("")],
            [true, false, false, false]
        );
    }

    fn root_with(program: &str, body: &str) -> (tempfile::TempDir, OsString) {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"w1":{}}}"#,
        )
        .expect("state");
        let script = dir.path().join(program);

        std::fs::write(&script, body).expect("script");
        let mut mode = std::fs::metadata(&script).expect("meta").permissions();

        std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
        std::fs::set_permissions(&script, mode).expect("chmod");

        (dir, script.into_os_string())
    }

    #[tokio::test]
    async fn orchestration_tabs_get_a_spec_with_no_workspace() {
        let (dir, program) = root_with(
            "ob",
            "#!/bin/sh\nprintf '{\"argv\":[\"%s\"],\"env\":{},\"cwd\":\"/r\"}' \"$2\"\n",
        );
        let root = answer(dir.path(), &program, "%40root").await;
        let explore = answer(dir.path(), &program, "%40explore").await;
        let other = answer(dir.path(), &program, "%40work").await;

        assert_eq!(
            [
                (root.status, root.body),
                (explore.status, explore.body),
                (other.status, other.body),
            ],
            [
                (200, r#"{"argv":["@root"],"env":{},"cwd":"/r"}"#.to_owned()),
                (
                    200,
                    r#"{"argv":["@explore"],"env":{},"cwd":"/r"}"#.to_owned()
                ),
                (404, r#"{"error":"no workspace @work"}"#.to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn the_childs_json_is_the_answer_and_a_failure_is_a_502() {
        let (dir, program) = root_with(
            "ob",
            "#!/bin/sh\nprintf '{\"argv\":[\"claude\"],\"env\":{},\"cwd\":\"/w\"}'\n",
        );
        let good = answer(dir.path(), &program, "w1").await;
        let missing = answer(dir.path(), &program, "w9").await;
        let bad = answer(dir.path(), &program, "%zz").await;
        let (broken_dir, broken) = root_with("ob", "#!/bin/sh\necho boom >&2\nexit 3\n");
        let failed = answer(broken_dir.path(), &broken, "w1").await;

        assert_eq!(
            [
                (good.status, good.body),
                (missing.status, missing.body),
                (bad.status, bad.body),
                (failed.status, failed.body),
            ],
            [
                (200, r#"{"argv":["claude"],"env":{},"cwd":"/w"}"#.to_owned()),
                (404, r#"{"error":"no workspace w9"}"#.to_owned()),
                (400, r#"{"error":"bad workspace name"}"#.to_owned()),
                (502, r#"{"error":"boom"}"#.to_owned()),
            ]
        );
    }
}
