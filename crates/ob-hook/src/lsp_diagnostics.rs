//! The post-edit diagnostics rule (`docs/lsp-system.md` section 4c, rule 3): after an Edit, Write or `MultiEdit` of a Rust or
//! TypeScript file, ask the language-server host for that file's errors and add them as context, labelled as the server's view.
//!
//! It never blocks and stays silent when nothing is known: the nudge is off, the host marker (`<meta>/lsp/<ws>.json`) does not
//! list the language as ready, the host does not answer within [`BOUND_MS`], or the file has no errors. The host is a port
//! ([`Host`]); until the obd host exists the hook runs with [`NoHost`], which answers nothing, so the rule is inert and costs a
//! marker read. rust-analyzer reports errors on code that compiles, so the text says so and `overbridge check` stays the gate;
//! the next check judges every shown set (`lsp_rules::check_finished`) and the verdicts feed the false-positive count.

use std::path::Path;

use serde_json::Value;

use crate::lsp_nudge::lang_of;
use crate::lsp_refuse::server_ready;
use crate::lsp_rules::{Tuning, check_finished, diagnostics_shown};
use crate::util::str_field;

/// How long the hook waits for the host's answer.
pub(crate) const BOUND_MS: u64 = 300;

/// The errors listed in the context; the rest are counted.
const MAX_SHOWN: usize = 5;

/// One error the server reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Diagnostic {
    pub line: u32,
    pub message: String,
}

/// A file's errors and how old the answer is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fresh {
    pub errors: Vec<Diagnostic>,
    pub age_ms: u64,
}

/// What the hook needs from the language-server host.
pub(crate) trait Host {
    /// The file's diagnostics after the last edit, waiting at most `bound_ms`; none when the host cannot say in time.
    fn diagnostics(&self, path: &str, bound_ms: u64) -> Option<Fresh>;
}

/// No host is running: every ask goes unanswered.
pub(crate) struct NoHost;

impl Host for NoHost {
    fn diagnostics(&self, _path: &str, _bound_ms: u64) -> Option<Fresh> {
        None
    }
}

/// The file an Edit, Write or `MultiEdit` call changed, with its language, when it is Rust or TypeScript.
fn edited(input: &Value) -> Option<(&str, &'static str)> {
    if !matches!(
        str_field(input, "tool_name"),
        Some("Edit" | "Write" | "MultiEdit")
    ) {
        return None;
    }

    let path = str_field(input.get("tool_input")?, "file_path").filter(|path| !path.is_empty())?;
    let lang = lang_of(path);

    (!lang.is_empty()).then_some((path, lang))
}

fn context(path: &str, fresh: &Fresh) -> String {
    let total = fresh.errors.len();
    let mut lines = vec![format!(
        "The language server's view, {} ms after your edit: {total} error{} in `{path}`. It can report errors on code that compiles, so treat this as a hint and let `overbridge check` decide.",
        fresh.age_ms,
        if total == 1 { "" } else { "s" },
    )];

    lines.extend(
        fresh
            .errors
            .iter()
            .take(MAX_SHOWN)
            .map(|error| format!("  line {}: {}", error.line, error.message)),
    );
    if total > MAX_SHOWN {
        lines.push(format!("  and {} more", total.saturating_sub(MAX_SHOWN)));
    }

    lines.join("\n")
}

/// The context a finished edit earns, when the host reports errors in the file.
pub(crate) fn diagnostics_advice(
    input: &Value,
    meta: &Path,
    ws: &str,
    now: u64,
    host: &dyn Host,
) -> Option<String> {
    let (path, lang) = edited(input)?;

    if !server_ready(meta, ws, lang) {
        return None;
    }

    let fresh = host
        .diagnostics(path, BOUND_MS)
        .filter(|answer| !answer.errors.is_empty())?;

    diagnostics_shown(
        &meta.join("lsp-nudge").join(format!("{ws}.json")),
        &crate::history::store_file(meta, "lsp-rules", ws),
        lang,
        now,
    );

    Some(context(path, &fresh))
}

/// A finished `overbridge check` judges the diagnostics shown before it: `passed` is false for a failed call.
pub(crate) fn judge_check(meta: &Path, ws: &str, passed: bool, now: u64) {
    check_finished(
        &meta.join("lsp-nudge").join(format!("{ws}.json")),
        &crate::history::store_file(meta, "lsp-rules", ws),
        passed,
        now,
        Tuning::default(),
    );
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    struct Answers(Option<Fresh>);

    impl Host for Answers {
        fn diagnostics(&self, _path: &str, bound_ms: u64) -> Option<Fresh> {
            assert_eq!(bound_ms, BOUND_MS);
            self.0.clone()
        }
    }

    fn meta(ready: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();

        fs::create_dir_all(dir.path().join("lsp")).unwrap();
        fs::write(
            dir.path().join("lsp/ws.json"),
            json!({"ready": ready}).to_string(),
        )
        .unwrap();

        dir
    }

    fn edit(path: &str) -> Value {
        json!({"tool_name": "Edit", "tool_input": {"file_path": path}})
    }

    fn errors(count: u32) -> Fresh {
        Fresh {
            errors: (1..=count)
                .map(|line| Diagnostic {
                    line,
                    message: format!("mismatched types {line}"),
                })
                .collect(),
            age_ms: 50,
        }
    }

    #[test]
    fn lists_the_errors_as_the_servers_view_and_caps_them() {
        let dir = meta(&["rust"]);
        let text = diagnostics_advice(
            &edit("/w/a.rs"),
            dir.path(),
            "ws",
            1,
            &Answers(Some(errors(7))),
        )
        .unwrap();

        assert!(text.starts_with(
            "The language server's view, 50 ms after your edit: 7 errors in `/w/a.rs`"
        ));
        assert!(text.contains("line 5: mismatched types 5") && !text.contains("line 6:"));
        assert!(text.ends_with("and 2 more"));
    }

    #[test]
    fn stays_silent_unless_the_host_answers_with_errors_for_a_ready_language() {
        let ready = meta(&["rust"]);
        let cases = [
            ("not ready", meta(&[]), edit("/w/a.rs"), Some(errors(1))),
            (
                "other language ready",
                meta(&["typescript"]),
                edit("/w/a.rs"),
                Some(errors(1)),
            ),
            ("no answer", meta(&["rust"]), edit("/w/a.rs"), None),
            (
                "no errors",
                meta(&["rust"]),
                edit("/w/a.rs"),
                Some(errors(0)),
            ),
            (
                "not code",
                meta(&["rust"]),
                edit("/w/a.md"),
                Some(errors(1)),
            ),
            (
                "not an edit",
                meta(&["rust"]),
                json!({"tool_name": "Read", "tool_input": {"file_path": "/w/a.rs"}}),
                Some(errors(1)),
            ),
        ];

        for (name, dir, input, answer) in cases {
            assert_eq!(
                diagnostics_advice(&input, dir.path(), "ws", 1, &Answers(answer)),
                None,
                "{name}"
            );
        }
        assert_eq!(
            diagnostics_advice(&edit("/w/a.rs"), ready.path(), "ws", 1, &NoHost),
            None
        );
    }

    #[test]
    fn a_passing_check_after_shown_errors_counts_a_false_positive() {
        let dir = meta(&["rust"]);

        diagnostics_advice(
            &edit("/w/a.rs"),
            dir.path(),
            "ws",
            10,
            &Answers(Some(errors(1))),
        )
        .unwrap();
        judge_check(dir.path(), "ws", true, 20);

        let log = fs::read_to_string(dir.path().join("lsp-rules/ws.jsonl")).unwrap();

        assert_eq!(
            log.lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap()["event"]
                    .as_str()
                    .unwrap()
                    .to_owned())
                .collect::<Vec<_>>(),
            vec!["fire", "false-positive"]
        );
    }
}
