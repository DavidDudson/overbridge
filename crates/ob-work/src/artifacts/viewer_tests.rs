//! `list_row` and `view_step` against the TypeScript ones (`tests/golden/tty/cases.json`), and the loop over a scripted terminal.

use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::scan::{Artifact, Dirs, Kind};
use super::viewer::{Action, RowStyle, ViewCtx, ViewState, list_row, run_viewer, view_step};
use crate::tty::Terminal;
use crate::tty::tests::input_of;

fn cases(name: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(include_str!("../../tests/golden/tty/cases.json"))
        .ok()
        .and_then(|all| all.get(name).and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn int(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(i64::MIN)
}

fn float(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(f64::NAN)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

#[test]
fn rows_match_typescript() {
    let all = cases("list");

    assert_eq!(all.len(), 31);

    for case in all {
        let art = member(&case, "art");
        let artifact = Artifact {
            id: text(art, "id"),
            ws: text(art, "ws"),
            kind: Kind::parse(&text(art, "kind")).unwrap_or(Kind::Plan),
            title: text(art, "title"),
            at: float(art, "at"),
            source: "s",
            path: None,
            body: None,
        };
        let width = usize::try_from(int(&case, "width")).unwrap_or(0);

        assert_eq!(
            list_row(
                &artifact,
                width,
                float(&case, "now"),
                RowStyle {
                    with_ws: flag(&case, "withWs"),
                    selected: flag(&case, "selected"),
                }
            ),
            text(&case, "out"),
            "{case}"
        );
    }
}

fn state_of(value: &Value) -> ViewState {
    ViewState {
        sel: int(value, "sel"),
        top: int(value, "top"),
        all: flag(value, "all"),
    }
}

#[test]
fn steps_match_typescript() {
    let all = cases("step");

    assert_eq!(all.len(), 239);

    for case in all {
        let ctx = member(&case, "ctx");
        let out = member(&case, "out");
        let (state, action) = view_step(
            state_of(member(&case, "state")),
            &input_of(member(&case, "input")),
            ViewCtx {
                count: int(ctx, "count"),
                doc_lines: int(ctx, "docLines"),
                height: int(ctx, "height"),
            },
        );
        let want = match text(out, "action").as_str() {
            "quit" => Action::Quit,
            "reload" => Action::Reload,
            "scope" => Action::Scope,
            "fold" => Action::Fold,
            _ => Action::None,
        };

        assert_eq!(state, state_of(member(out, "state")), "{case}");
        assert_eq!(action, want, "{case}");
    }
}

/// A terminal that answers with the chunks it was given, then closes.
struct Scripted {
    chunks: VecDeque<&'static str>,
    written: Vec<String>,
}

impl Terminal for Scripted {
    fn size(&self) -> (usize, usize) {
        (120, 8)
    }

    fn read(&mut self, _wait: Duration) -> Option<Vec<u8>> {
        self.chunks
            .pop_front()
            .map(|chunk| chunk.as_bytes().to_vec())
    }

    fn write(&mut self, frame: &str) {
        self.written.push(frame.to_owned());
    }
}

#[test]
fn an_empty_workspace_says_so_and_q_closes() {
    let dirs = Dirs {
        root: Path::new("/nonexistent/ob-viewer-golden"),
        claude: None,
        now_ms: 0.0,
    };
    let mut terminal = Scripted {
        chunks: VecDeque::from(["", "q", "j"]),
        written: Vec::new(),
    };

    run_viewer(&mut terminal, &dirs, Some("alpha"), None, &|| 0.0);

    assert_eq!(terminal.chunks.len(), 1, "q closes before j is read");
    assert_eq!(
        terminal.written.len(),
        1,
        "an unchanged frame is not written again"
    );

    let frame = terminal.written.join("");

    assert!(frame.contains("Artifacts (0) · alpha"));
    assert!(
        frame.contains("nothing yet: plans, handoffs, reviews and registered content show here")
    );
    assert!(frame.contains("j/k scroll  space/b page"));
}
