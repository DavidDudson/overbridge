use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ob_checks::{Call, Move, MoveError, QueueData, RecentCheck, Source, Ticket, Tool};
use ob_pane::{Flow, Input, Pane as _, Size};
use pretty_assertions::assert_eq;
use tempfile::TempDir;

use super::{Host, PerfPane};

const SIZE: Size = Size {
    height: 30,
    width: 120,
};

const PERF: &str = r#"{"at":1,"idle":[],"windows":{"24h":{
  "workspaces":[
    {"ws":"alpha","summary":{"turns":3,"turnMs":60000,"modelMs":9000}},
    {"ws":"beta","summary":{"turns":5,"turnMs":120000,"modelMs":1000}}],
  "repos":[{"repo":"overbridge","count":4,"ms":8000,"queuedMs":10,"failed":1}],
  "commands":[],"denials":[]}}}"#;

#[derive(Default)]
struct Calls {
    refreshes: Vec<bool>,
}

struct Checks {
    killed: Rc<RefCell<Vec<String>>>,
}

impl Source for Checks {
    fn queue(&mut self, _: i64) -> QueueData {
        QueueData::default()
    }

    fn move_check(&mut self, _: &str, _: Move) -> Result<(), MoveError> {
        Ok(())
    }

    fn kill_check(&mut self, name: &str) -> Option<Ticket> {
        self.killed.borrow_mut().push(name.to_owned());

        None
    }

    fn checks(&mut self, _: i64, _: i64) -> Vec<RecentCheck> {
        Vec::new()
    }

    fn calls(&mut self, _: Tool, _: i64, _: i64) -> Vec<Call> {
        Vec::new()
    }
}

struct Fake {
    checks: Checks,
    calls: Rc<RefCell<Calls>>,
    now: i64,
    focused: bool,
    answer: Result<(), String>,
    perf: PathBuf,
    usage: Option<String>,
}

impl Host for Fake {
    fn now_ms(&self) -> i64 {
        self.now
    }

    fn refresh(&mut self, force: bool) -> Result<(), String> {
        self.calls.borrow_mut().refreshes.push(force);

        self.answer.clone()
    }

    fn focused(&self) -> bool {
        self.focused
    }

    fn perf(&mut self) -> Option<String> {
        std::fs::read_to_string(&self.perf).ok()
    }

    fn usage(&mut self) -> Option<String> {
        self.usage.clone()
    }

    fn checks(&mut self) -> &mut dyn Source {
        &mut self.checks
    }
}

fn fake(focused: bool) -> (Fake, Rc<RefCell<Calls>>) {
    let calls = Rc::new(RefCell::new(Calls::default()));
    let host = Fake {
        checks: Checks {
            killed: Rc::default(),
        },
        calls: Rc::clone(&calls),
        now: 1_000,
        focused,
        answer: Ok(()),
        perf: PathBuf::new(),
        usage: None,
    };

    (host, calls)
}

fn meta(perf: &str) -> TempDir {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("{err}"));

    std::fs::write(dir.path().join("perf.json"), perf).unwrap_or_else(|err| panic!("{err}"));

    dir
}

fn plain(rows: &[String]) -> String {
    let mut out = String::new();

    for row in rows {
        let mut escaped = false;

        for letter in row.chars() {
            match (escaped, letter) {
                (_, '\u{1b}') => escaped = true,
                (true, 'm') => escaped = false,
                (false, _) => out.push(letter),
                (true, _) => {}
            }
        }
        out.push('\n');
    }

    out
}

fn press(pane: &mut PerfPane<'_>, keys: &[&str]) -> Vec<Flow> {
    keys.iter()
        .map(|key| pane.on_input(&Input::Key((*key).to_owned()), SIZE))
        .collect()
}

fn screen(pane: &PerfPane<'_>) -> String {
    plain(&pane.render(SIZE))
}

#[test]
fn opens_on_the_day_dashboard() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let pane = PerfPane::new(&mut host);

    assert!(screen(&pane).contains("Stats dashboard · 24h"));
}

#[test]
fn v_shows_sessions_by_time_in_turns_and_b_the_repos() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    press(&mut pane, &["v"]);
    let sessions = screen(&pane);

    assert!(sessions.contains("Stats · 24h · by in turns ▼"));
    assert!(sessions.find("beta") < sessions.find("alpha"));

    press(&mut pane, &["b"]);

    assert!(screen(&pane).contains("overbridge"));
}

#[test]
fn v_reaches_the_commands_and_denials_views_and_an_empty_one_says_so() {
    let rich = r#"{"at":1,"idle":[],"windows":{"24h":{
  "commands":[{"source":"bash","label":"cargo test","cls":"test","count":3,"ms":9000,"maxMs":4000,"failed":0,"queuedMs":0,"fulls":[],"ctx":0,"ctxN":0}],
  "denials":[{"source":"guard","rule":"no-git-switch","reason":"r","count":7,"workspaces":["alpha"],"tools":["Bash"],"commandClasses":[],"firstAt":1,"lastAt":2}]}}}"#;

    for (file, expect) in [
        (rich, ["cargo test", "no-git-switch"]),
        (PERF, ["no commands yet", "no denials:"]),
    ] {
        let dir = meta(file);
        let (mut host, _) = fake(true);
        host.perf = dir.path().join("perf.json");
        let mut pane = PerfPane::new(&mut host);

        press(&mut pane, &["v", "v"]);
        let commands = screen(&pane);
        press(&mut pane, &["v"]);
        let denials = screen(&pane);

        assert!(!commands.trim().is_empty(), "commands blank");
        assert!(!denials.trim().is_empty(), "denials blank");
        assert!(commands.contains(expect[0]), "{commands}");
        assert!(denials.contains(expect[1]), "{denials}");
    }
}

#[test]
fn v_reaches_usage_machine_and_errors_and_an_empty_file_never_renders_blank() {
    let golden = include_str!("../../../ob-history/tests/golden/perf/perf.json");

    for (file, expect) in [
        (golden, ["beta", "Machine · 24h", "boom 0"]),
        (PERF, ["no ", "no machine samples yet", "no "]),
    ] {
        let dir = meta(file);
        let (mut host, _) = fake(true);
        host.perf = dir.path().join("perf.json");
        let mut pane = PerfPane::new(&mut host);
        let mut seen = Vec::new();

        press(&mut pane, &["v", "v", "v", "v"]);
        for _view in 0..3 {
            seen.push(screen(&pane));
            press(&mut pane, &["v"]);
        }

        for (text, want) in seen.iter().zip(expect) {
            assert!(!text.trim().is_empty(), "blank view");
            assert!(text.contains(want), "{want}: {text}");
        }
    }
}

#[test]
fn v_reaches_procs_from_the_sample_and_without_one_says_no_sample() {
    let usage = r#"{"at":1.5,"groups":[{"name":"alpha","kind":"workspace","cpuPercent":12.5,"rssKb":2048,"procs":2,"roots":[],"subagents":[]}]}"#;

    for (sample, expect) in [(Some(usage), "alpha"), (None, "no sample yet")] {
        let dir = meta(PERF);
        let (mut host, _) = fake(true);
        host.usage = sample.map(str::to_owned);
        host.perf = dir.path().join("perf.json");
        let mut pane = PerfPane::new(&mut host);

        press(&mut pane, &["v", "v", "v", "v", "v", "v", "v"]);
        let text = screen(&pane);

        assert!(text.contains(expect), "{expect}: {text}");
    }
}

#[test]
fn a_sort_key_resorts_and_keeps_the_cursor_on_its_row() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    press(&mut pane, &["v", "j", ">"]);
    let sessions = screen(&pane);

    assert!(sessions.contains("by model ▼"));
    assert!(sessions.find("alpha") < sessions.find("beta"));
}

#[test]
fn w_steps_the_window_and_an_empty_window_says_so() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    press(&mut pane, &["v", "w"]);

    let sessions = screen(&pane);

    assert!(sessions.contains("Stats · 7d"));
    assert!(sessions.contains("no history yet"));
}

#[test]
fn r_asks_obd_to_force_a_rebuild_and_a_failure_is_shown() {
    let dir = meta(PERF);
    let (mut host, calls) = fake(true);

    host.answer = Err("server unavailable. Showing the last views".to_owned());
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);
    let flow = press(&mut pane, &["r"]);

    let waiting = screen(&pane);

    pane.work();

    assert_eq!(flow, vec![Flow::Work]);
    assert!(waiting.contains("reloading…"));
    assert_eq!(calls.borrow().refreshes, vec![true]);
    assert!(screen(&pane).contains("server unavailable. Showing the last views"));
}

#[test]
fn a_hidden_pane_polls_rarely_and_a_focused_one_every_tick() {
    let (mut hidden, hidden_calls) = fake(false);
    let (mut shown, shown_calls) = fake(true);

    PerfPane::new(&mut hidden).tick();
    PerfPane::new(&mut shown).tick();

    assert_eq!(hidden_calls.borrow().refreshes, Vec::<bool>::new());
    assert_eq!(shown_calls.borrow().refreshes, vec![false]);
}

#[test]
fn an_unreadable_file_keeps_the_last_views_and_says_so() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    std::fs::write(dir.path().join("perf.json"), "{").unwrap_or_else(|err| panic!("{err}"));
    pane.tick();

    let shown = screen(&pane);

    assert!(
        shown.contains("perf views unreadable: EOF while parsing an object at line 1 column 1")
    );
    assert!(shown.contains("Stats dashboard · 24h"));

    // A later successful rebuild must not clear it while there is nothing better to show.
    std::fs::remove_file(dir.path().join("perf.json")).unwrap_or_else(|err| panic!("{err}"));
    pane.tick();

    assert!(screen(&pane).contains("perf views unreadable"));
}

#[test]
fn v_walks_the_check_views_after_procs_and_wraps_to_the_dashboard() {
    let dir = meta(PERF);
    let (mut host, calls) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    press(&mut pane, &["v", "v", "v", "v", "v", "v", "v"]);

    for title in [
        "Check queue",
        "Recent checks (24h)",
        "Recent Bash calls (1h)",
        "Recent REPL calls (1h)",
        "Recent tool calls (1h)",
        "Stats dashboard",
    ] {
        press(&mut pane, &["v"]);
        assert!(screen(&pane).contains(title), "{title}");
    }
    assert_eq!(calls.borrow().refreshes, Vec::<bool>::new());
}

#[test]
fn w_and_r_in_a_call_view_change_its_window_without_a_rebuild() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    press(
        &mut pane,
        &["v", "v", "v", "v", "v", "v", "v", "v", "v", "v"],
    );

    assert_eq!(press(&mut pane, &["r", "w"]), vec![Flow::Stay, Flow::Stay]);
    assert!(screen(&pane).contains("Recent Bash calls (24h)"));
}

#[test]
fn q_quits() {
    let dir = meta(PERF);
    let (mut host, _) = fake(true);
    host.perf = dir.path().join("perf.json");
    let mut pane = PerfPane::new(&mut host);

    assert_eq!(press(&mut pane, &["q"]), vec![Flow::Quit]);
}
