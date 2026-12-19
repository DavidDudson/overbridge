//! `overbridge diff panel toggle|close`: the targeted diff panel's state file and the column it opens in, as `updatePanel` of `src/diff-panel.ts` and `showDiffPanel` of `src/panes.ts` do.
//!
//! The file is `<meta>/diff-panel/<ws>.json`, written under a `.lock` folder. A usage error, a flag it does not read, `--ws`, a held
//! lock, a path it would normalise, a number that is not a whole one and a tab with no diff column (TypeScript opens the overlay)
//! stay with TypeScript; each is decided before anything is written.

use std::path::Path;

use ob_cli::Env;
use ob_mux::{Mux as _, exec, tmux};
use serde_json::Value;

use crate::diff::absolute;
use crate::{Exit, Io};

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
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
    Close,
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

/// `parsePanel`; Err for a number TypeScript would keep as a fraction.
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

/// `panelStep`: the state after one event; none when a sequence would overflow.
fn step(state: &State, event: Event<'_>) -> Option<Stepped> {
    match (state, event) {
        (State::Closed { .. }, Event::Close) => Some(Stepped::Same),
        (State::Open { seq, .. }, Event::Close) => Some(Stepped::To(State::Closed {
            seq: seq.checked_add(1)?,
        })),
        (State::Closed { seq } | State::Open { seq, .. }, Event::Toggle { target, now }) => {
            let seq = seq.checked_add(1)?;
            let shut = matches!(state, State::Open { target: open, .. } if same(open, target));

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

/// `JSON.stringify` of the state, in the key order TypeScript builds it.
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
    /// How the panel shows once open: nothing to do, respawning the column, or only TypeScript can say (no column).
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
    /// No diff column (the overlay), or no multiplexer to read: TypeScript's.
    Fallback,
}

/// tmux, through `ob-mux`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tmux;

impl Tmux {
    pub(crate) fn client() -> Option<tmux::Client<exec::System>> {
        let var = |name: &str| std::env::var(name).ok();

        var("TMUX")?;

        Some(tmux::Client::new(
            exec::System::default(),
            tmux::Options {
                session: var("OVERBRIDGE_SESSION").unwrap_or_else(|| "workspaces".to_owned()),
                in_session: true,
                own_pane: var("TMUX_PANE"),
                conf: None,
            },
        ))
    }

    /// The command that runs the TypeScript CLI, `$OVERBRIDGE_SELF` split on spaces. `diff pane` is TypeScript's, and this
    /// program reaches it only through its own fallback, so with no such command TypeScript runs the whole `diff panel`.
    fn own() -> Option<Vec<String>> {
        let own = std::env::var("OVERBRIDGE_SELF")
            .ok()
            .filter(|own| !own.is_empty())?;

        Some(own.split(' ').map(str::to_owned).collect())
    }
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
        let Some(client) = Self::client() else {
            return Plan::Fallback;
        };
        let panes = client.list_panes();
        let live = |title: String| {
            panes
                .iter()
                .find(|pane| !pane.exited && pane.tab == ws && pane.title == title)
        };

        if live(format!("{ws} · diff (viewer)")).is_some() {
            return Plan::Nothing;
        }
        let Some(column) = live(format!("{ws} · diff")) else {
            return Plan::Fallback;
        };

        if turn_scope(meta, ws) {
            return Plan::Nothing;
        }

        if Self::own().is_none() {
            return Plan::Fallback;
        }

        Plan::Respawn(column.id.clone())
    }

    fn respawn(&self, column: &str, ws: &str) -> bool {
        let (Some(client), Some(mut command)) = (Self::client(), Self::own()) else {
            return false;
        };

        command.extend(["diff", "pane", "--ws", ws].map(str::to_owned));

        client.respawn_pane(column, &command)
    }
}

/// Write `state` to the panel's file; false when the lock is held or the folder is not writable.
pub(crate) fn store(meta: &Path, ws: &str, event: Event<'_>) -> Option<State> {
    let dir = meta.join("diff-panel");
    let file = dir.join(format!("{ws}.json"));
    let lock = dir.join(format!("{ws}.json.lock"));

    std::fs::create_dir_all(&dir).ok()?;
    std::fs::DirBuilder::new().create(&lock).ok()?;

    let done = (|| {
        let prev = match std::fs::read_to_string(&file) {
            Ok(raw) => parse(&raw).ok()?,
            Err(_) => CLOSED,
        };
        let next = step(&prev, event)?;

        match next {
            Stepped::Same => Some(prev),
            Stepped::To(state) => {
                ob_fs::write_atomic(&file, render(&state).as_bytes()).ok()?;

                Some(state)
            }
        }
    })();

    drop(std::fs::remove_dir(&lock));

    done
}

/// Parse `--edit v --path v --turn-at v` and the one word; None for anything else.
fn parse_args(env: &Env, args: &[&str]) -> Option<(bool, Option<Target>)> {
    let (mut word, mut edit, mut path, mut turn_at) = (None, None, None, None);
    let mut rest = args.iter();

    while let Some(arg) = rest.next() {
        match *arg {
            "--edit" => edit = Some((*rest.next()?).to_owned()),
            "--path" => path = Some(absolute(env, rest.next()?)?),
            "--turn-at" => {
                let digits = rest.next()?;

                turn_at = Some(
                    digits
                        .chars()
                        .all(|digit| digit.is_ascii_digit())
                        .then(|| digits.parse::<i64>().ok())
                        .flatten()?,
                );
            }
            flag if flag.starts_with('-') => return None,
            other if word.is_none() => word = Some(other),
            _ => return None,
        }
    }

    match word? {
        "close" if edit.is_none() && path.is_none() && turn_at.is_none() => Some((false, None)),
        "toggle" => Some((true, Some(target_of(edit, path, turn_at)?))),
        _ => None,
    }
}

/// Run `diff panel` with `args` (the words after it).
pub(crate) fn run(env: &Env, panes: &dyn Panes, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (Some(ws), Some((toggle, target))) = (
        env.name
            .as_deref()
            .filter(|ws| !ws.is_empty() && !ws.contains('/')),
        parse_args(env, args),
    ) else {
        return Exit::Fallback;
    };
    let meta = env.meta();
    let Ok(now) = i64::try_from(io.now_ms) else {
        return Exit::Fallback;
    };
    let event = match &target {
        Some(target) if toggle => Event::Toggle { target, now },
        _ => Event::Close,
    };

    // what showing the panel takes is read before anything is written, so a fallback leaves no trace
    let plan = if toggle {
        match panes.plan(&meta, ws) {
            Plan::Fallback => return Exit::Fallback,
            shown @ (Plan::Nothing | Plan::Respawn(_)) => shown,
        }
    } else {
        Plan::Nothing
    };
    let Some(state) = store(&meta, ws, event) else {
        return Exit::Fallback;
    };

    if let (State::Open { .. }, Plan::Respawn(column)) = (&state, &plan)
        && !panes.respawn(column, ws)
    {
        // a panel that could not be shown must not stay open: the next press would close it unseen
        drop(store(&meta, ws, Event::Close));
        drop(writeln!(
            io.err,
            "overbridge: could not open the panel in the diff column"
        ));

        return Exit::Code(1);
    }

    Exit::Code(0)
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
    fn a_close_shuts_an_open_panel_and_leaves_a_closed_one_unwritten() {
        let open = toggled(&CLOSED, &edit(), 5);

        assert_eq!(
            step(&open, Event::Close),
            Some(Stepped::To(State::Closed { seq: 2 }))
        );
        assert_eq!(step(&CLOSED, Event::Close), Some(Stepped::Same));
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

        (dir, env)
    }

    fn go(env: &Env, panes: &Fake, args: &[&str]) -> (Exit, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = run(
            env,
            panes,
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

    /// The files TypeScript wrote for the same four events (`tests/golden/diff-panel-file.txt`, one line each).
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

            assert_eq!(run(&env, &panes, args, &mut io), Exit::Code(0));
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
    #[case(&["toggle"])]
    #[case(&["toggle", "--edit", "x"])]
    #[case(&["toggle", "--turn-at", "1.5"])]
    #[case(&["toggle", "--turn-at", "5", "--ws", "other"])]
    #[case(&["close", "--turn-at", "5"])]
    #[case(&["open"])]
    #[case(&[])]
    fn what_it_does_not_read_is_typescripts_and_writes_nothing(#[case] args: &[&str]) {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        assert_eq!(go(&env, &panes, args).0, Exit::Fallback);
        assert_eq!(file(&env), "");
    }

    #[test]
    fn a_tab_with_no_diff_column_is_typescripts_and_writes_nothing() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Fallback, true);

        assert_eq!(
            go(&env, &panes, &["toggle", "--turn-at", "5"]).0,
            Exit::Fallback
        );
        assert_eq!(file(&env), "");
    }

    #[test]
    fn a_held_lock_is_typescripts() {
        let (_d, env) = world();
        let panes = Fake::new(Plan::Nothing, true);

        std::fs::create_dir_all(env.meta().join("diff-panel/w.json.lock")).expect("lock");

        assert_eq!(
            go(&env, &panes, &["toggle", "--turn-at", "5"]).0,
            Exit::Fallback
        );
    }
}
