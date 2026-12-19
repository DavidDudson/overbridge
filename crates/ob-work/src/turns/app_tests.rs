//! The pane over a scripted terminal and a fake host: keys move the cursor, point the diff column and open things.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Duration;

use pretty_assertions::assert_eq;

use crate::tty::Terminal;

use super::app::{App, Host, Switch};
use super::model::{Record, RecordKind, RingTurn, TurnEntry, TurnFile};

/// A host whose ring holds two finished turns, the older one with two files; it records what the pane asked of it.
#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
}

impl Host for Fake {
    fn ring(&self) -> Vec<RingTurn> {
        let file = |path: &str| TurnFile {
            repo: "app".to_owned(),
            path: path.to_owned(),
            added: 1,
            deleted: 0,
        };

        vec![
            RingTurn {
                at: 1_000,
                ended_at: Some(2_000),
                ended: true,
                prompt: Some("first".to_owned()),
                files: vec![file("a.rs"), file("b.rs")],
            },
            RingTurn {
                at: 3_000,
                ended_at: Some(4_000),
                ended: true,
                prompt: Some("second".to_owned()),
                files: vec![],
            },
        ]
    }

    fn records(&self, _since: u64) -> Vec<Record> {
        vec![Record {
            at: 1_500,
            kind: RecordKind::Tool {
                tool: "Edit".to_owned(),
                label: None,
            },
        }]
    }

    fn now_ms(&self) -> u64 {
        10_000
    }

    fn clock(&self, _ms: u64) -> String {
        "12:00:00".to_owned()
    }

    fn signature(&self) -> String {
        "same".to_owned()
    }

    fn focused(&self) -> bool {
        true
    }

    fn show_turn(&self, at: Option<u64>) {
        self.calls.borrow_mut().push(format!("turn {at:?}"));
    }

    fn focus_file(&self, repo: &str, path: &str) -> bool {
        self.calls.borrow_mut().push(format!("file {repo}/{path}"));

        true
    }

    fn toggle(&self, switch: Switch) {
        self.calls.borrow_mut().push(format!("toggle {switch:?}"));
    }

    fn open_editor(&self, turn: &TurnEntry, picked: Option<&TurnFile>) -> String {
        self.calls.borrow_mut().push(format!(
            "editor {} {:?}",
            turn.at,
            picked.map(|file| file.path.clone())
        ));

        "opened".to_owned()
    }

    fn open_overlay(&self) -> Option<String> {
        self.calls.borrow_mut().push("overlay".to_owned());

        None
    }

    fn focus_diff_pane(&self) {
        self.calls.borrow_mut().push("focus".to_owned());
    }

    fn want_rows(&self, rows: usize) -> bool {
        self.calls.borrow_mut().push(format!("rows {rows}"));

        true
    }
}

/// Feeds scripted input chunks, then closes; keeps every frame written.
struct Script {
    input: VecDeque<&'static str>,
    frames: Vec<String>,
}

impl Terminal for Script {
    fn size(&self) -> (usize, usize) {
        (100, 12)
    }

    fn read(&mut self, _wait: Duration) -> Option<Vec<u8>> {
        self.input
            .pop_front()
            .map(|chunk| chunk.as_bytes().to_vec())
    }

    fn write(&mut self, frame: &str) {
        self.frames.push(frame.to_owned());
    }
}

fn drive(keys: &[&'static str]) -> (Vec<String>, Vec<String>) {
    let host = Fake::default();
    let mut term = Script {
        input: keys.iter().copied().collect(),
        frames: Vec::new(),
    };

    App::new(&host).run(&mut term);

    (host.calls.into_inner(), term.frames)
}

#[test]
fn the_cursor_starts_on_the_newest_turn_and_follows_it() {
    let (calls, frames) = drive(&[]);

    assert_eq!(
        calls,
        vec!["turn None".to_owned(), "rows 4".to_owned()],
        "the newest turn is pointed at as None"
    );
    assert_eq!(frames.len(), 1, "one frame is painted");
    assert_eq!(
        frames.first().is_some_and(|frame| frame.contains("second")),
        true,
        "the newest turn is listed"
    );
}

#[test]
fn moving_down_pins_the_older_turn_and_expanding_lists_its_files() {
    let (calls, frames) = drive(&["j", "l", "j", "j"]);

    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("turn") || call.starts_with("file"))
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            "turn None",
            "turn Some(1000)",
            "turn Some(1000)",
            "turn Some(1000)",
            "file app/a.rs",
            "turn Some(1000)",
            "file app/b.rs"
        ],
        "the diff follows the cursor and each file is handed over once"
    );
    assert_eq!(
        frames
            .last()
            .is_some_and(|frame| frame.contains("app/b.rs")),
        true,
        "the expanded files are drawn"
    );
}

#[test]
fn other_keys_ask_the_host() {
    let (calls, _frames) = drive(&["e", "d", "f", "m", "c"]);

    assert_eq!(
        calls
            .into_iter()
            .filter(|call| !call.starts_with("rows") && !call.starts_with("turn"))
            .collect::<Vec<_>>(),
        vec![
            "editor 3000 None",
            "overlay",
            "focus",
            "toggle Mode",
            "toggle Context"
        ],
        "each key reaches the host"
    );
}
