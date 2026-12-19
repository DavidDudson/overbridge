//! Refuse-once for a whole read of a long Rust or TypeScript file (`docs/lsp-system.md` section 4c, "refuse-once"): the first such
//! Read is answered with the outline-first advice and does not run; the identical repeat passes.
//!
//! It is off unless every gate holds, and any doubt means no refusal:
//! - the nudge is on (`OVERBRIDGE_LSP_NUDGE`) and `OVERBRIDGE_NO_LSP_REFUSE` is not set;
//! - `<meta>/lsp-promotion.json`, written by `overbridge history --by lsp`, is at most a week old and says the rule runs at
//!   `refuse-once` or `deny` and was not demoted (the fold's entry conditions and its demotion thresholds live in `ob-history`);
//! - `<meta>/lsp/<ws>.json`, the marker the obd host keeps, lists the file's language as ready;
//! - the call is the main agent's (a subagent call carries an `agent_id`) and the Read has no `offset` and no `limit`.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::lsp_nudge::lang_of;
use crate::lsp_rules::{Hit, Tuning, WHOLE_FILE_READ, opted_in, refuse_once};
use crate::util::str_field;

/// The promotion marker is trusted this long.
const MARKER_MAX_AGE_MS: u64 = 7 * 24 * 3_600_000;

/// A file larger than this is not counted line by line; it is treated as long.
const COUNT_MAX_BYTES: u64 = 4 * 1024 * 1024;

fn read_json(file: &Path) -> Value {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// Milliseconds as seconds, to the second.
fn seconds(millis: u64) -> f64 {
    f64::from(u32::try_from(millis / 1000).unwrap_or(u32::MAX))
}

/// Whether the promotion marker lets the rule refuse.
fn promoted(meta: &Path, now: u64) -> bool {
    let marker = read_json(&meta.join("lsp-promotion.json"));
    let fresh = marker
        .get("at")
        .and_then(Value::as_f64)
        .is_some_and(|at| seconds(now) - at / 1000.0 <= seconds(MARKER_MAX_AGE_MS));
    let rule = marker
        .get("rules")
        .and_then(|rules| rules.get(WHOLE_FILE_READ));
    let step = rule.and_then(|item| str_field(item, "step"));
    let demoted = rule
        .and_then(|item| item.get("demoted"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    fresh && !demoted && matches!(step, Some("refuse-once" | "deny"))
}

/// Whether the host says a server for `lang` is ready for this workspace.
pub(crate) fn server_ready(meta: &Path, ws: &str, lang: &str) -> bool {
    read_json(&meta.join("lsp").join(format!("{ws}.json")))
        .get("ready")
        .and_then(Value::as_array)
        .is_some_and(|ready| ready.iter().any(|item| item.as_str() == Some(lang)))
}

fn line_count(path: &str) -> Option<u64> {
    let size = fs::metadata(path).ok()?.len();

    if size > COUNT_MAX_BYTES {
        return Some(u64::MAX);
    }

    let bytes = fs::read(path).ok()?;

    u64::try_from(String::from_utf8_lossy(&bytes).lines().count()).ok()
}

fn message(path: &str, lang: &str) -> String {
    let name = if lang == "rust" { "Rust" } else { "TypeScript" };

    format!(
        "`{path}` is a long {name} file. Outline first: the `LSP` tool with operation `documentSymbol` on it lists its types and functions with line ranges, then Read just the part you need with offset and limit. Need the whole file? Repeat this exact Read and it will pass. This is asked once per file, and again after ten quiet minutes."
    )
}

/// The refusal for a `PreToolUse` call, none when the call goes ahead.
pub(crate) fn refusal(
    meta: &Path,
    ws: &str,
    input: &Value,
    now: u64,
    tuning: Tuning,
) -> Option<String> {
    if !opted_in(meta, ws)
        || str_field(input, "tool_name") != Some("Read")
        || str_field(input, "agent_id").is_some_and(|id| !id.is_empty())
    {
        return None;
    }

    let args = input.get("tool_input")?;
    let ranged = ["offset", "limit"]
        .iter()
        .any(|key| args.get(key).is_some_and(|value| !value.is_null()));
    let path = str_field(args, "file_path").filter(|path| !path.is_empty())?;
    let lang = lang_of(path);

    if ranged
        || lang.is_empty()
        || !promoted(meta, now)
        || !server_ready(meta, ws, lang)
        || line_count(path)? < tuning.whole_file_lines
    {
        return None;
    }

    let hit = Hit {
        rule: WHOLE_FILE_READ,
        key: path.to_owned(),
        lang,
    };

    refuse_once(
        &meta.join("lsp-nudge").join(format!("{ws}.json")),
        &crate::history::store_file(meta, "lsp-rules", ws),
        &hit,
        now,
        tuning,
    )
    .then(|| message(path, lang))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    struct Setup {
        dir: tempfile::TempDir,
        file: String,
    }

    fn setup(lines: usize, marker: &Value, ready: &Value) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("big.rs");

        fs::write(&file, "fn a() {}\n".repeat(lines)).unwrap();
        fs::write(dir.path().join("lsp-promotion.json"), marker.to_string()).unwrap();
        fs::create_dir_all(dir.path().join("lsp")).unwrap();
        fs::write(dir.path().join("lsp/ws.json"), ready.to_string()).unwrap();
        fs::create_dir_all(dir.path().join("lsp-optin")).unwrap();
        fs::write(dir.path().join("lsp-optin/ws"), "").unwrap();

        Setup {
            file: file.to_string_lossy().into_owned(),
            dir,
        }
    }

    fn active() -> Value {
        json!({"at": 2_000_000_000_000.0_f64, "rules": {"whole-file-read": {"step": "refuse-once", "demoted": false}}})
    }

    fn read(file: &str, extra: &Value) -> Value {
        let mut input = json!({"tool_name": "Read", "tool_input": {"file_path": file}});

        if let (Some(object), Some(more)) = (input.as_object_mut(), extra.as_object()) {
            object.extend(more.clone());
        }

        input
    }

    const NOW: u64 = 2_000_000_000_000;

    #[test]
    fn refuses_once_then_the_identical_repeat_passes() {
        let env = setup(400, &active(), &json!({"ready": ["rust"]}));
        let input = read(&env.file, &json!({}));
        let first = refusal(env.dir.path(), "ws", &input, NOW, Tuning::default());
        let second = refusal(env.dir.path(), "ws", &input, NOW + 1, Tuning::default());

        assert!(first.is_some_and(
            |text| text.contains("documentSymbol") && text.contains("Repeat this exact Read")
        ));
        assert_eq!(second, None);
    }

    #[test]
    fn every_gate_that_fails_lets_the_read_through() {
        let ready = json!({"ready": ["rust"]});
        let cases = [
            (
                "not promoted",
                setup(
                    400,
                    &json!({"at": 2_000_000_000_000.0_f64, "rules": {"whole-file-read": {"step": "nudge", "demoted": false}}}),
                    &ready,
                ),
                json!({}),
            ),
            (
                "demoted",
                setup(
                    400,
                    &json!({"at": 2_000_000_000_000.0_f64, "rules": {"whole-file-read": {"step": "refuse-once", "demoted": true}}}),
                    &ready,
                ),
                json!({}),
            ),
            (
                "stale marker",
                setup(
                    400,
                    &json!({"at": 1.0, "rules": {"whole-file-read": {"step": "refuse-once", "demoted": false}}}),
                    &ready,
                ),
                json!({}),
            ),
            (
                "server not ready",
                setup(400, &active(), &json!({"ready": []})),
                json!({}),
            ),
            (
                "not opted in",
                {
                    let env = setup(400, &active(), &ready);
                    fs::remove_file(env.dir.path().join("lsp-optin/ws")).unwrap();
                    env
                },
                json!({}),
            ),
            ("short file", setup(50, &active(), &ready), json!({})),
            (
                "ranged read",
                setup(400, &active(), &ready),
                json!({"tool_input": {"file_path": "x", "limit": 50}}),
            ),
            (
                "subagent",
                setup(400, &active(), &ready),
                json!({"agent_id": "sub-1"}),
            ),
        ];

        for (name, env, extra) in cases {
            let mut input = read(&env.file, &extra);

            if name == "ranged read" {
                input["tool_input"]["file_path"] = json!(env.file);
            }

            assert_eq!(
                refusal(env.dir.path(), "ws", &input, NOW, Tuning::default()),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn a_file_that_is_not_rust_or_typescript_is_never_refused() {
        let env = setup(400, &active(), &json!({"ready": ["rust"]}));
        let text = env.dir.path().join("big.md");

        fs::write(&text, "line\n".repeat(400)).unwrap();

        assert_eq!(
            refusal(
                env.dir.path(),
                "ws",
                &read(&text.to_string_lossy(), &json!({})),
                NOW,
                Tuning::default()
            ),
            None
        );
    }
}
