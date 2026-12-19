//! The session over a scripted terminal and a scripted git.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use ob_cli::Env;
use pretty_assertions::assert_eq;

use crate::diff_git::DiffGit;

use super::data::Deps;
use super::session::{Session, Term, Wake};
use super::step::Column;

const DIFF: &str = include_str!("../../tests/golden/diff-show-input.txt");

const STATE: &str = r#"{"version":1,"workspaces":{"w":{"repos":{"app":{"branch":"b"}}}}}"#;

/// Git as a script: the same diff for every read, and a merge base.
struct Fake;

impl DiffGit for Fake {
    fn trimmed(&self, _dir: &Path, args: &[&str]) -> Option<String> {
        match args.first().copied() {
            Some("symbolic-ref") => Some("main".to_owned()),
            Some("merge-base") => Some("abc123".to_owned()),
            _ => None,
        }
    }

    fn raw(
        &self,
        _dir: &Path,
        _args: &[String],
        _env: &[(&str, &str)],
        _limit: Duration,
    ) -> Option<String> {
        Some(DIFF.to_owned())
    }

    fn tree(&self, _dir: &Path) -> Option<String> {
        None
    }

    fn difft(&self) -> bool {
        false
    }
}

/// A terminal that hands out the script, then ends the input, and keeps every write.
struct Script {
    wakes: VecDeque<Wake>,
    taken: Rc<Cell<usize>>,
    written: Rc<RefCell<Vec<String>>>,
}

impl Term for Script {
    fn size(&self) -> (usize, usize) {
        (100, 20)
    }

    fn write(&mut self, text: &str) {
        self.written.borrow_mut().push(text.to_owned());
    }

    fn next(&mut self, _wait: Duration) -> Wake {
        self.taken.set(self.taken.get().saturating_add(1));

        self.wakes.pop_front().unwrap_or(Wake::Closed)
    }

    fn now_ms(&self) -> i64 {
        1_000
    }
}

struct Ran {
    env: Env,
    _dir: tempfile::TempDir,
    taken: usize,
    written: String,
}

fn run_with(column: Column, before: impl Fn(&Env), keys: &[&str]) -> Ran {
    let dir = tempfile::tempdir().expect("tempdir");
    let meta = dir.path().join(".overbridge");

    std::fs::create_dir_all(&meta).expect("meta");
    std::fs::write(meta.join("state.json"), STATE).expect("state");
    std::fs::write(
        dir.path().join("repos.toml"),
        "[repos.app]\ndefault_branch = \"main\"\n",
    )
    .expect("repos");
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().join("w/app"),
        name: Some("w".to_owned()),
    };

    before(&env);
    let clock = |_ms: i64| "09:30".to_owned();
    let deps = Deps {
        env: &env,
        git: &Fake,
        ws: "w",
        layers: None,
        clock: &clock,
    };
    let taken = Rc::new(Cell::new(0));
    let written = Rc::new(RefCell::new(Vec::new()));
    let wakes = keys
        .iter()
        .map(|keys| Wake::Input((*keys).to_owned()))
        .collect();

    Session::new(
        &deps,
        Script {
            wakes,
            taken: Rc::clone(&taken),
            written: Rc::clone(&written),
        },
        column,
    )
    .run();
    let written = written.borrow().concat();

    Ran {
        taken: taken.get(),
        written,
        env,
        _dir: dir,
    }
}

fn nothing(_env: &Env) {}

#[test]
fn the_overlay_draws_the_list_and_q_closes_it() {
    let ran = run_with(Column::Overlay, nothing, &["q", "j"]);

    assert_eq!(ran.taken, 1, "q ends the loop before the next wake");
    assert!(ran.written.contains(" Files (1)"), "{}", ran.written);
    assert!(
        ran.written.contains("branch \u{b7} focused"),
        "{}",
        ran.written
    );
    assert!(
        ran.written.ends_with("\u{1b}[?1006l\u{1b}[?1049l")
            || ran.written.contains("\u{1b}[?1049l"),
        "{}",
        ran.written
    );
}

#[test]
fn the_tab_column_has_no_list_and_never_closes_on_q() {
    let ran = run_with(Column::Tab, nothing, &["q", "j"]);

    assert_eq!(
        ran.taken, 3,
        "q reads git again; only the end of the input ends the loop"
    );
    assert!(!ran.written.contains(" Files ("), "{}", ran.written);
    assert!(ran.written.contains("q refresh"), "{}", ran.written);
}

#[test]
fn a_key_flips_the_mode_and_keeps_it_in_the_view_file() {
    let ran = run_with(Column::Overlay, nothing, &["v", "t", "q"]);
    let view = std::fs::read_to_string(ran.env.meta().join("diff-view/w.json")).expect("view file");

    assert_eq!(view, r#"{"scope":"turn","mode":"full","relaxed":false}"#);
}

#[test]
fn a_panel_for_a_lost_turn_says_so_and_q_closes_only_the_panel() {
    let open = |env: &Env| {
        let dir = env.meta().join("diff-panel");

        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("w.json"),
            r#"{"open":true,"target":{"kind":"turn","at":5},"seq":3,"lastInputAt":1000}"#,
        )
        .expect("panel");
    };
    let ran = run_with(Column::Overlay, open, &["q", "q"]);
    let panel =
        std::fs::read_to_string(ran.env.meta().join("diff-panel/w.json")).expect("panel file");

    assert_eq!(panel, r#"{"open":false,"seq":4}"#);
    assert!(
        ran.written.contains("panel \u{b7} turn 09:30"),
        "{}",
        ran.written
    );
    assert!(
        ran.written.contains("that turn is no longer recorded"),
        "{}",
        ran.written
    );
    assert_eq!(
        ran.taken, 2,
        "the first q closed the panel, the second closed the viewer"
    );
}
