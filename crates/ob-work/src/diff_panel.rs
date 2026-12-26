//! `overbridge diff panel toggle|close`: the targeted diff panel's state file and column.
//!
//! `<meta>/diff-panel/<ws>.json` is written under a `.lock` folder, waited for as `diff focus` waits. A tab with no diff column gets the viewer
//! overlay. A non-integer turn time is a usage error.

use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_mux::{Mux as _, MuxPane};
use serde_json::Value;

use crate::diff::{LOCK_STALE, LOCK_WAIT, absolute, acquire};
use crate::diff_overlay::{Overlay, client, own_command};
use crate::diff_ws::{Failure, workspace};
use crate::node_args::parse as parse_words;
use crate::{Exit, Io};

const IDLE_MS: i64 = 30_000;

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Edit {
        id: String,
        path: String,
        turn_at: Option<i64>,
    },
    Turn {
        at: i64,
    },
}

/// The stored state: closed, or open on a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum State {
    Closed {
        seq: i64,
    },
    Open {
        target: Target,
        seq: i64,
        last_input_at: i64,
    },
}

/// A toggle (with the clock) or a close.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Event<'a> {
    Toggle { target: &'a Target, now: i64 },
    Touch { seq: Option<i64>, now: i64 },
    Close { seq: Option<i64> },
}

pub(crate) const CLOSED: State = State::Closed { seq: 0 };

/// A whole number the field holds; None when absent or not a number, Err when it is not a whole one.
fn whole(object: &serde_json::Map<String, Value>, key: &str) -> Result<Option<i64>, ()> {
    match object.get(key) {
        Some(Value::Number(number)) => number.as_i64().map(Some).ok_or(()),
        _ => Ok(None),
    }
}

fn text<'a>(object: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

/// Err for a number that is not whole.
pub(crate) fn parse(raw: &str) -> Result<State, ()> {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(raw) else {
        return Ok(CLOSED);
    };
    let seq = whole(&object, "seq")?.unwrap_or(0);
    let closed = State::Closed { seq };
    let (true, Some(Value::Object(target))) = (
        object.get("open") == Some(&Value::Bool(true)),
        object.get("target"),
    ) else {
        return Ok(closed);
    };
    let last_input_at = whole(&object, "lastInputAt")?.unwrap_or(0);

    match text(target, "kind") {
        Some("edit") => {
            let (Some(id), Some(path)) = (text(target, "id"), text(target, "path")) else {
                return Ok(closed);
            };

            Ok(if id.is_empty() || path.is_empty() {
                closed
            } else {
                State::Open {
                    target: Target::Edit {
                        id: id.to_owned(),
                        path: path.to_owned(),
                        turn_at: whole(target, "turnAt")?,
                    },
                    seq,
                    last_input_at,
                }
            })
        }
        Some("turn") => Ok(whole(target, "at")?.map_or(closed, |at| State::Open {
            target: Target::Turn { at },
            seq,
            last_input_at,
        })),
        _ => Ok(closed),
    }
}

fn same(left: &Target, right: &Target) -> bool {
    match (left, right) {
        (Target::Edit { id: one, .. }, Target::Edit { id: two, .. }) => one == two,
        (Target::Turn { at: one }, Target::Turn { at: two }) => one == two,
        (Target::Edit { .. }, Target::Turn { .. }) | (Target::Turn { .. }, Target::Edit { .. }) => {
            false
        }
    }
}

/// What an event does to the stored state.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stepped {
    /// Nothing changes, so nothing is written.
    Same,
    To(State),
}

/// The state after one event; none when a sequence would overflow.
fn step(state: &State, event: Event<'_>) -> Option<Stepped> {
    match (state, event) {
        (State::Closed { .. }, Event::Close { .. } | Event::Touch { .. }) => Some(Stepped::Same),
        (
            State::Open { seq, .. },
            Event::Close { seq: shown } | Event::Touch { seq: shown, .. },
        ) if shown.is_some_and(|shown| shown != *seq) => Some(Stepped::Same),
        (State::Open { seq, .. }, Event::Close { .. }) => Some(Stepped::To(State::Closed {
            seq: seq.checked_add(1)?,
        })),
        (State::Open { target, seq, .. }, Event::Touch { now, .. }) => {
            Some(Stepped::To(State::Open {
                target: target.clone(),
                seq: *seq,
                last_input_at: now,
            }))
        }
        (State::Closed { seq } | State::Open { seq, .. }, Event::Toggle { target, now }) => {
            let seq = seq.checked_add(1)?;
            let shut = matches!(
                state,
                State::Open { target: open, last_input_at, .. }
                    if same(open, target) && now.saturating_sub(*last_input_at) < IDLE_MS
            );

            Some(Stepped::To(if shut {
                State::Closed { seq }
            } else {
                State::Open {
                    target: target.clone(),
                    seq,
                    last_input_at: now,
                }
            }))
        }
    }
}

/// `JSON.stringify` of the state, keeping its key order.
fn render(state: &State) -> String {
    let string = |value: &str| Value::from(value).to_string();

    match state {
        State::Closed { seq } => format!(r#"{{"open":false,"seq":{seq}}}"#),
        State::Open {
            target,
            seq,
            last_input_at,
        } => {
            let target = match target {
                Target::Edit { id, path, turn_at } => format!(
                    r#"{{"kind":"edit","id":{},"path":{}{}}}"#,
                    string(id),
                    string(path),
                    turn_at.map_or_default(|at| format!(r#","turnAt":{at}"#))
                ),
                Target::Turn { at } => format!(r#"{{"kind":"turn","at":{at}}}"#),
            };

            format!(
                r#"{{"open":true,"target":{target},"seq":{seq},"lastInputAt":{last_input_at}}}"#
            )
        }
    }
}

#[must_use]
pub fn current(meta: &Path, ws: &str, now_ms: i64) -> (i64, Option<Target>) {
    let state = std::fs::read_to_string(meta.join("diff-panel").join(format!("{ws}.json")))
        .ok()
        .and_then(|raw| parse(&raw).ok())
        .unwrap_or(CLOSED);

    match state {
        State::Closed { seq } => (seq, None),
        State::Open {
            seq,
            target,
            last_input_at,
        } => (
            seq,
            (now_ms.saturating_sub(last_input_at) < IDLE_MS).then_some(target),
        ),
    }
}

#[must_use]
pub fn recorded_edit(meta: &Path, ws: &str, id: &str) -> Option<(String, String)> {
    let raw =
        std::fs::read_to_string(meta.join("diff-panel").join(format!("{ws}.edits.jsonl"))).ok()?;

    for line in raw.lines().rev().filter(|line| !line.is_empty()) {
        let Ok(Value::Object(record)) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if record.get("id").and_then(Value::as_str) == Some(id) {
            let field = |key: &str| {
                text(&record, key)
                    .filter(|found| !found.is_empty())
                    .map(str::to_owned)
            };

            return Some((field("path")?, field("patch")?));
        }
    }

    None
}

/// What the flags name: an edit (`--edit` and `--path`, with the turn it ran in), or a turn (`--turn-at` alone).
fn target_of(edit: Option<String>, path: Option<String>, turn_at: Option<i64>) -> Option<Target> {
    match (edit, path, turn_at) {
        (Some(id), Some(path), turn_at) => Some(Target::Edit { id, path, turn_at }),
        (None, None, Some(at)) => Some(Target::Turn { at }),
        _ => None,
    }
}

/// Everything the panel touches outside its own file: the panes, the diff view and the command the column runs.
pub(crate) trait Panes {
    /// How the panel shows once open: nothing to do, respawning the column, or the overlay (no column).
    fn plan(&self, meta: &Path, ws: &str) -> Plan;
    /// Respawn the column into `diff pane`; false when it could not.
    fn respawn(&self, column: &str, ws: &str) -> bool;
}

/// What showing an open panel takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Plan {
    /// A live viewer polls for it, or the column's turn scope does.
    Nothing,
    /// Respawn this column pane into `diff pane`.
    Respawn(String),
    /// No diff column: open the viewer overlay.
    Overlay,
}

/// tmux, through `ob-mux`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tmux;

impl Tmux {
    /// The tmux client of the session this runs in, when there is one.
    pub(crate) fn client() -> Option<ob_mux::tmux::Client<ob_mux::exec::System>> {
        client()
    }
}

fn plan_of(panes: &[MuxPane], ws: &str, turn_scope: impl FnOnce() -> bool) -> Plan {
    let tab = || panes.iter().filter(|pane| !pane.exited && pane.tab == ws);
    let titled = |title: String| tab().find(|pane| pane.title == title);

    if tab().next().is_none() || titled(format!("{ws} \u{b7} diff (viewer)")).is_some() {
        return Plan::Nothing;
    }
    let Some(column) = titled(format!("{ws} \u{b7} diff")) else {
        return Plan::Overlay;
    };

    if turn_scope() {
        return Plan::Nothing;
    }

    Plan::Respawn(column.id.clone())
}

/// Whether the saved view is the turn scope, which the viewer in the column follows without a respawn.
fn turn_scope(meta: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta.join("diff-view").join(format!("{ws}.json")))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .is_some_and(|view| view.get("scope").and_then(Value::as_str) == Some("turn"))
}

impl Panes for Tmux {
    fn plan(&self, meta: &Path, ws: &str) -> Plan {
        let panes = client().map_or_else(Vec::new, |client| client.list_panes());

        plan_of(&panes, ws, || turn_scope(meta, ws))
    }

    fn respawn(&self, column: &str, ws: &str) -> bool {
        let mut command = own_command();

        command.extend(["diff", "pane", "--ws", ws].map(str::to_owned));

        client().is_some_and(|client| client.respawn_pane(column, &command))
    }
}

/// Write the state `event` leads to; the error is the message after `overbridge: `.
pub(crate) fn store(
    meta: &Path,
    ws: &str,
    event: Event<'_>,
    wait: Duration,
) -> Result<State, Failure> {
    let dir = meta.join("diff-panel");
    let file = dir.join(format!("{ws}.json"));
    let lock = dir.join(format!("{ws}.json.lock"));

    std::fs::create_dir_all(&dir).map_err(|failure| format!("{}: {failure}", dir.display()))?;

    if !acquire(&lock, wait, LOCK_STALE) {
        return Err(format!("diff-panel: {} is held. Try again", lock.display()).into());
    }
    let done = (|| {
        let prev = match std::fs::read_to_string(&file) {
            Ok(raw) => parse(&raw).map_err(|()| {
                format!("diff-panel: {} holds a fractional number", file.display())
            })?,
            Err(_) => CLOSED,
        };
        let next = step(&prev, event)
            .ok_or_else(|| format!("diff-panel: {} holds a number out of range", file.display()))?;

        match next {
            Stepped::Same => Ok(prev),
            Stepped::To(state) => ob_fs::write_atomic(&file, render(&state).as_bytes())
                .map(|()| state)
                .map_err(|failure| Failure(format!("{}: {failure}", file.display()))),
        }
    })();

    drop(std::fs::remove_dir(&lock));

    done
}

const USAGE: &str = "usage: overbridge diff panel toggle (--edit <id> --path <file> [--turn-at <ms>] | --turn-at <ms>) [--ws name]\n       overbridge diff panel (close | touch) [--seq n] [--ws name]";

/// `Number(text)` as far as a turn time goes: whole and non-negative; None for anything else.
fn turn_time(text: &str) -> Option<i64> {
    let text = text.trim();

    if text.is_empty() {
        return Some(0);
    }
    text.parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && number.fract() == 0.0 && *number >= 0.0)
        .and_then(|_| text.trim_start_matches('+').parse::<i64>().ok())
}

enum Ask {
    Toggle(Target),
    Touch(Option<i64>),
    Close(Option<i64>),
}

/// What the words ask: `(workspace flag, toggle, target)`, or the usage text.
fn parse_args(env: &Env, args: &[&str]) -> Result<(Option<String>, Ask), Failure> {
    let found =
        parse_words(args, &[], &["ws", "edit", "path", "turn-at", "seq"]).map_err(Failure::from)?;
    let ws = found.value("ws").map(str::to_owned);
    let seq = found
        .value("seq")
        .map(|text| text.parse::<i64>().map_err(|_invalid| Failure::from(USAGE)))
        .transpose()?;

    match found.positionals.as_slice() {
        [word] if word == "close" => Ok((ws, Ask::Close(seq))),
        [word] if word == "touch" => Ok((ws, Ask::Touch(seq))),
        [word] if word == "toggle" => {
            let turn_at = found
                .value("turn-at")
                .map(|text| turn_time(text).ok_or_else(|| Failure::from(USAGE)))
                .transpose()?;
            let path = found
                .value("path")
                .map(|path| absolute(env, path).ok_or_else(|| Failure::from(USAGE)))
                .transpose()?;
            let target = target_of(found.value("edit").map(str::to_owned), path, turn_at)
                .ok_or_else(|| Failure::from(USAGE))?;

            Ok((ws, Ask::Toggle(target)))
        }
        _ => Err(USAGE.into()),
    }
}

/// Run `diff panel` with `args` (the words after it).
pub(crate) fn run(
    env: &Env,
    panes: &dyn Panes,
    overlay: &dyn Overlay,
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    run_waiting(
        env,
        &Wiring {
            panes,
            overlay,
            wait: LOCK_WAIT,
        },
        args,
        io,
    )
}

/// What the panel acts through, and how long it waits for its lock.
struct Wiring<'a> {
    panes: &'a dyn Panes,
    overlay: &'a dyn Overlay,
    wait: Duration,
}

fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    drop(writeln!(io.err, "overbridge: {message}"));

    Exit::Code(1)
}

fn run_waiting(env: &Env, wiring: &Wiring<'_>, args: &[&str], io: &mut Io<'_>) -> Exit {
    let Wiring {
        panes,
        overlay,
        wait,
    } = *wiring;
    let (flag, ask) = match parse_args(env, args) {
        Ok(parsed) => parsed,
        Err(message) => return refuse(io, &message.0),
    };
    let ws = match workspace(env, flag.as_deref()) {
        Ok(ws) => ws,
        Err(message) => return refuse(io, &message.0),
    };
    let meta = env.meta();
    let now = i64::try_from(io.now_ms).unwrap_or(i64::MAX);
    let event = match &ask {
        Ask::Toggle(target) => Event::Toggle { target, now },
        Ask::Touch(seq) => Event::Touch { seq: *seq, now },
        Ask::Close(seq) => Event::Close { seq: *seq },
    };
    let state = match store(&meta, &ws, event, wait) {
        Ok(state) => state,
        Err(message) => return refuse(io, &message.0),
    };

    if !matches!((&ask, state), (Ask::Toggle(_), State::Open { .. })) {
        return Exit::Code(0);
    }
    let shown = match panes.plan(&meta, &ws) {
        Plan::Nothing => Ok(()),
        Plan::Respawn(column) if panes.respawn(&column, &ws) => Ok(()),
        Plan::Respawn(_) => Err("could not open the panel in the diff column".into()),
        Plan::Overlay => overlay.open(env, &ws),
    };

    shown.map_or_else(
        |message| {
            // a panel that could not be shown must not stay open: the next press would close it unseen
            drop(store(&meta, &ws, Event::Close { seq: None }, wait));

            refuse(io, &message.0)
        },
        |()| Exit::Code(0),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn edit() -> Target {
        Target::Edit {
            id: "toolu_1".to_owned(),
            path: "/ws/a.ts".to_owned(),
            turn_at: None,
        }
    }

    fn toggled(state: &State, target: &Target, now: i64) -> State {
        step(state, Event::Toggle { target, now }).map_or(CLOSED, |done| match done {
            Stepped::To(state) => state,
            Stepped::Same => CLOSED,
        })
    }

    #[rstest]
    #[case::no_tab_of_the_workspace(&[("other \u{b7} claude", "other")], false, Plan::Nothing)]
    #[case::a_viewer_is_open(&[("w \u{b7} diff (viewer)", "w")], false, Plan::Nothing)]
    #[case::no_column(&[("w \u{b7} claude", "w")], false, Plan::Overlay)]
    #[case::a_column(&[("w \u{b7} diff", "w")], false, Plan::Respawn("%0".to_owned()))]
    #[case::a_column_in_turn_scope(&[("w \u{b7} diff", "w")], true, Plan::Nothing)]
    fn the_panel_plan_follows_the_panes_of_the_tab(
        #[case] panes: &[(&str, &str)],
        #[case] turn: bool,
        #[case] want: Plan,
    ) {
        let panes: Vec<MuxPane> = panes
            .iter()
            .enumerate()
            .map(|(index, (title, tab))| MuxPane {
                id: format!("%{index}"),
                title: (*title).to_owned(),
                tab: (*tab).to_owned(),
                exited: false,
            })
            .collect();

        assert_eq!(plan_of(&panes, "w", || turn), want);
    }

    #[test]
    fn a_toggle_opens_then_closes_the_same_target_and_retargets_another() {
        let turn = Target::Turn { at: 1_000 };
        let open = toggled(&CLOSED, &edit(), 5);

        assert_eq!(
            open,
            State::Open {
                target: edit(),
                seq: 1,
                last_input_at: 5
            }
        );
        assert_eq!(toggled(&open, &edit(), 6), State::Closed { seq: 2 });
        assert_eq!(
            toggled(&open, &turn, 6),
            State::Open {
                target: turn,
                seq: 2,
                last_input_at: 6
            }
        );
    }

    #[test]
    fn a_press_on_a_panel_left_idle_opens_it_again() {
        let open = toggled(&CLOSED, &edit(), 5);

        assert_eq!(
            toggled(&open, &edit(), 30_005),
            State::Open {
                target: edit(),
                seq: 2,
                last_input_at: 30_005
            }
        );
    }

    #[test]
    fn a_close_shuts_an_open_panel_and_leaves_a_closed_one_unwritten() {
        let open = toggled(&CLOSED, &edit(), 5);

        assert_eq!(
            step(&open, Event::Close { seq: None }),
            Some(Stepped::To(State::Closed { seq: 2 }))
        );
        assert_eq!(
            step(&CLOSED, Event::Close { seq: None }),
            Some(Stepped::Same)
        );
    }

    #[test]
    fn a_touch_restarts_the_shown_panel_and_a_stale_sequence_changes_nothing() {
        let open = toggled(&CLOSED, &edit(), 5);
        let touch = |seq| Event::Touch { seq, now: 9 };

        assert_eq!(
            step(&open, touch(Some(1))),
            Some(Stepped::To(State::Open {
                target: edit(),
                seq: 1,
                last_input_at: 9
            }))
        );
        assert_eq!(step(&open, touch(Some(0))), Some(Stepped::Same));
        assert_eq!(
            step(&open, Event::Close { seq: Some(0) }),
            Some(Stepped::Same)
        );
    }

    #[rstest]
    #[case("nope", Ok(CLOSED))]
    #[case("[]", Ok(CLOSED))]
    #[case(r#"{"open":true,"seq":2,"lastInputAt":3,"target":{"kind":"edit"}}"#, Ok(State::Closed { seq: 2 }))]
    #[case(r#"{"open":true,"seq":2,"target":{"kind":"turn","at":9}}"#, Ok(State::Open { target: Target::Turn { at: 9 }, seq: 2, last_input_at: 0 }))]
    #[case(r#"{"open":true,"seq":1.5,"target":{"kind":"turn","at":9}}"#, Err(()))]
    fn a_file_is_read_as_typescript_reads_it(#[case] raw: &str, #[case] want: Result<State, ()>) {
        assert_eq!(parse(raw), want);
    }

    #[rstest]
    #[case(CLOSED, r#"{"open":false,"seq":0}"#)]
    #[case(
        State::Open { target: Target::Edit { id: "a\"b".to_owned(), path: "/p".to_owned(), turn_at: Some(7) }, seq: 3, last_input_at: 9 },
        r#"{"open":true,"target":{"kind":"edit","id":"a\"b","path":"/p","turnAt":7},"seq":3,"lastInputAt":9}"#
    )]
    #[case(
        State::Open { target: Target::Turn { at: 1000 }, seq: 1, last_input_at: 2 },
        r#"{"open":true,"target":{"kind":"turn","at":1000},"seq":1,"lastInputAt":2}"#
    )]
    fn the_file_keeps_typescripts_key_order(#[case] state: State, #[case] want: &str) {
        assert_eq!(render(&state), want);
    }

    struct Fake {
        plan: Plan,
        respawns: RefCell<Vec<String>>,
        works: bool,
        asked: Cell<u32>,
    }

    impl Fake {
        fn new(plan: Plan, works: bool) -> Self {
            Self {
                plan,
                respawns: RefCell::default(),
                works,
                asked: Cell::new(0),
            }
        }
    }

    impl Panes for Fake {
        fn plan(&self, _meta: &Path, _ws: &str) -> Plan {
            self.asked.set(self.asked.get().saturating_add(1));

            self.plan.clone()
        }

        fn respawn(&self, column: &str, ws: &str) -> bool {
            self.respawns.borrow_mut().push(format!("{column} {ws}"));

            self.works
        }
    }

    fn world() -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().join("w/app"),
            name: Some("w".to_owned()),
        };

        std::fs::create_dir_all(env.meta()).expect("meta");
        std::fs::write(
            env.meta().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{"repos":{}},"x":{"repos":{}}}}"#,
        )
        .expect("state");

        (dir, env)
    }

    /// The overlay opens recorded, working or refused.
    struct Overlays(RefCell<Vec<String>>, Result<(), Failure>);

    impl Overlay for Overlays {
        fn show(&self, env: &Env, ws: &str) -> Result<(), Failure> {
            self.open(env, ws)
        }

        fn open(&self, _env: &Env, ws: &str) -> Result<(), Failure> {
            self.0.borrow_mut().push(ws.to_owned());

            self.1.clone()
        }
    }

    fn go(env: &Env, panes: &Fake, args: &[&str]) -> (Exit, String) {
        go_over(env, panes, &Overlays(RefCell::default(), Ok(())), args)
    }

    fn go_over(env: &Env, panes: &Fake, overlay: &Overlays, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run_waiting(
            env,
            &Wiring {
                panes,
                overlay,
                wait: Duration::ZERO,
            },
            args,
            &mut Io {
                now_ms: 1_700,
                out: &mut out,
                err: &mut err,
            },
        );

        (exit, String::from_utf8_lossy(&err).into_owned())
    }

    fn file(env: &Env) -> String {
        std::fs::read_to_string(env.meta().join("diff-panel/w.json")).unwrap_or_default()
    }

    #[test]
    fn a_toggle_writes_the_state_and_respawns_the_column_and_a_second_closes_it() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Respawn("%4".to_owned()), true);
        let args = [
            "toggle",
            "--edit",
            "toolu_1",
            "--path",
            "/ws/a.ts",
            "--turn-at",
            "900",
        ];

        assert_eq!(go(&env, &panes, &args), (Exit::Code(0), String::new()));
        assert_eq!(
            file(&env),
            r#"{"open":true,"target":{"kind":"edit","id":"toolu_1","path":"/ws/a.ts","turnAt":900},"seq":1,"lastInputAt":1700}"#
        );
        assert_eq!(panes.respawns.take(), vec!["%4 w".to_owned()]);

        assert_eq!(go(&env, &panes, &args).0, Exit::Code(0));
        assert_eq!(file(&env), r#"{"open":false,"seq":2}"#);
        assert_eq!(panes.respawns.take(), Vec::<String>::new());
        assert!(
            !env.meta().join("diff-panel/w.json.lock").exists(),
            "lock left behind"
        );
    }

    /// `tests/golden/diff-panel-file.txt`: the file after each of four events, one line each.
    #[test]
    fn the_file_is_what_typescript_writes() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);
        let steps: [&[&str]; 4] = [
            &[
                "toggle",
                "--edit",
                "toolu_1",
                "--path",
                "/ws/a b.ts",
                "--turn-at",
                "900",
            ],
            &["toggle", "--turn-at", "1000"],
            &["close"],
            &["toggle", "--edit", "t\"2", "--path", "/ü.ts"],
        ];
        let want = include_str!("../tests/golden/diff-panel-file.txt").lines();
        let mut got = Vec::new();

        for (args, now) in steps.iter().zip([1_700, 1_800, 0, 1_900]) {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut io = Io {
                now_ms: now,
                out: &mut out,
                err: &mut err,
            };

            assert_eq!(
                run_waiting(
                    &env,
                    &Wiring {
                        panes: &panes,
                        overlay: &Overlays(RefCell::default(), Ok(())),
                        wait: Duration::ZERO
                    },
                    args,
                    &mut io,
                ),
                Exit::Code(0)
            );
            got.push(file(&env));
        }

        assert_eq!(
            got.iter().map(String::as_str).collect::<Vec<_>>(),
            want.collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_close_of_a_closed_panel_writes_nothing() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(go(&env, &panes, &["close"]).0, Exit::Code(0));
        assert_eq!(file(&env), "");
        assert_eq!(panes.asked.get(), 0);
    }

    #[test]
    fn a_column_that_cannot_be_respawned_leaves_the_panel_closed() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Respawn("%4".to_owned()), false);

        assert_eq!(
            go(&env, &panes, &["toggle", "--turn-at", "5"]),
            (
                Exit::Code(1),
                "overbridge: could not open the panel in the diff column\n".to_owned()
            )
        );
        assert_eq!(file(&env), r#"{"open":false,"seq":2}"#);
    }

    #[test]
    fn a_path_with_dots_is_normalised_as_node_resolves_it() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(
            go(
                &env,
                &panes,
                &["toggle", "--path", "/a/../b", "--edit", "x"]
            )
            .0,
            Exit::Code(0)
        );
        assert!(file(&env).contains(r#""path":"/b""#), "{}", file(&env));
    }

    #[rstest]
    #[case(&["toggle"], USAGE)]
    #[case(&["toggle", "--edit", "x"], USAGE)]
    #[case(&["toggle", "--turn-at", "1.5"], USAGE)]
    #[case(&["toggle", "--turn-at", "x"], USAGE)]
    #[case(&["open"], USAGE)]
    #[case(&[], USAGE)]
    #[case(&["toggle", "--turn-at", "5", "--ws", "other"], "no workspace 'other'")]
    #[case(&["toggle", "--turn-at"], "Option '--turn-at <value>' argument missing")]
    fn a_bad_command_line_is_refused_and_writes_nothing(#[case] args: &[&str], #[case] want: &str) {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(
            go(&env, &panes, args),
            (Exit::Code(1), format!("overbridge: {want}\n"))
        );
        assert_eq!(file(&env), "");
    }

    #[test]
    fn a_close_ignores_the_flags_it_does_not_use() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(
            go(&env, &panes, &["close", "--turn-at", "x"]),
            (Exit::Code(0), String::new())
        );
    }

    #[test]
    fn the_flag_names_the_workspace() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(
            go(&env, &panes, &["toggle", "--turn-at", "5", "--ws", "x"]).0,
            Exit::Code(0)
        );
        assert_eq!(
            std::fs::read_to_string(env.meta().join("diff-panel/x.json")).unwrap_or_default(),
            r#"{"open":true,"target":{"kind":"turn","at":5},"seq":1,"lastInputAt":1700}"#
        );
    }

    #[test]
    fn a_tab_with_no_diff_column_gets_the_overlay_and_a_refused_one_closes_the_panel() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Overlay, true);
        let overlays = Overlays(RefCell::default(), Ok(()));

        assert_eq!(
            go_over(&env, &panes, &overlays, &["toggle", "--turn-at", "5"]),
            (Exit::Code(0), String::new())
        );
        assert_eq!(overlays.0.take(), vec!["w".to_owned()]);

        let refused = Overlays(
            RefCell::default(),
            Err("could not open the diff viewer".into()),
        );

        assert_eq!(
            go_over(&env, &panes, &refused, &["toggle", "--turn-at", "6"]),
            (
                Exit::Code(1),
                "overbridge: could not open the diff viewer\n".to_owned()
            )
        );
        assert_eq!(file(&env), r#"{"open":false,"seq":3}"#);
    }

    #[test]
    fn a_held_lock_is_refused_once_the_wait_is_over() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        std::fs::create_dir_all(env.meta().join("diff-panel/w.json.lock")).expect("lock");

        let (exit, err) = go(&env, &panes, &["toggle", "--turn-at", "5"]);

        assert_eq!(exit, Exit::Code(1));
        assert!(
            err.contains("diff-panel: ") && err.ends_with("w.json.lock is held. Try again\n"),
            "{err}"
        );
    }
}
