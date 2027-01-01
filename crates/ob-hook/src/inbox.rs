//! Handing the workspace inbox to its Claude, as context or by waking it.
//!
//! The waiter is an `asyncRewake` hook: exit 2 wakes an idle Claude with stderr, and what the user is typing is left alone.

use std::fs;
use std::path::Path;
use std::time::Duration;

use ob_fs::Pace;
use ob_fs::inbox::Route;

use crate::unanswered;
use serde_json::Value;

use crate::calls;
use crate::env::Env;
use crate::state::{Activity, State, open_question, read_state, record_state};
use crate::util::str_field;

/// Claude caps one hook string at 10,000 characters.
const LIMIT: usize = 9_000;
/// The least room worth filling after other advice.
const ROOM_MIN: usize = 1_000;
const POLL: Duration = Duration::from_secs(1);
/// The process list is read every this many polls.
const ALIVE_EVERY: u64 = 5;
/// How long a turn's end may take to close its turn, which the end of a turn races.
const CLOSE_POLLS: u64 = 6;
const HEADER: &str = "overbridge inbox (each event is delivered once, so act on it now):";

/// The unread events for this call, marked read. Only the main Claude of a workspace or orchestration tab gets them, never a subagent.
pub(crate) fn context(
    env: &Env,
    input: &Value,
    advice: usize,
    pace: &impl Pace,
    now_ms: u64,
) -> Option<String> {
    // too little room would cut the event to nothing, so it waits for the next call
    let room = LIMIT.checked_sub(advice).filter(|room| *room >= ROOM_MIN)?;
    let ws = env.ws()?;
    let event = str_field(input, "hook_event_name").unwrap_or("");

    if str_field(input, "agent_id").is_some()
        || !matches!(event, "PostToolUse" | "UserPromptSubmit" | "SessionStart")
    {
        return None;
    }
    let route = match event {
        "UserPromptSubmit" => Route::Prompt,
        // compaction fires this in the middle of a turn
        "SessionStart" if str_field(input, "source") != Some("compact") => Route::Wake,
        _ => Route::ToolCall,
    };
    let events = ob_inbox::take_unread(
        &env.meta(),
        ws,
        ob_fs::inbox::Delivery {
            limit: room,
            now_ms,
            route: &|_| route,
        },
        pace,
    )
    .ok()??;

    unanswered::clear_on_ship(&env.meta(), ws, &events);

    Some(format!("{HEADER}\n{events}"))
}

/// One waiter process and what it asks of the machine.
pub struct Waiter<'a> {
    pub meta: &'a Path,
    pub ws: &'a str,
    /// Whether the end of a turn started it, so what it finds at once was held for that end.
    pub turn_ended: bool,
    /// This process, so a newer waiter can replace it.
    pub own: u32,
    /// Whether its Claude is still running.
    pub alive: &'a dyn Fn() -> bool,
    /// Epoch milliseconds.
    pub now: &'a dyn Fn() -> u64,
    /// Starts a turn: a woken Claude fires no prompt hook to start one.
    pub start_turn: &'a dyn Fn(),
}

impl std::fmt::Debug for Waiter<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Waiter")
            .field("ws", &self.ws)
            .finish_non_exhaustive()
    }
}

/// Whether a running process is the waiter of `ws`.
pub fn held(meta: &Path, ws: &str, running: &dyn Fn(u32) -> bool) -> bool {
    fs::read_to_string(meta.join("inbox").join(format!("{ws}.waiter")))
        .ok()
        .and_then(|token| token.parse().ok())
        .is_some_and(running)
}

/// Wait until the workspace has unread events and take them.
///
/// None once a newer waiter replaced this one or its Claude is gone, so nothing is marked read for a session that cannot show it.
pub fn wait(waiting: &Waiter<'_>, pace: &impl Pace) -> Option<String> {
    let Waiter {
        meta,
        ws,
        own,
        alive,
        now,
        turn_ended,
        start_turn,
    } = *waiting;
    let waiter = ob_fs::inbox::waiter_path(meta, ws);
    let token = own.to_string();

    fs::create_dir_all(meta.join("inbox")).ok()?;
    fs::write(&waiter, &token).ok()?;
    let held = turn_ended && ob_fs::inbox::has_unread(meta, ws);
    let mut polls = 0_u64;

    loop {
        if fs::read_to_string(&waiter).ok()? != token
            || (polls.checked_rem(ALIVE_EVERY) == Some(0) && !alive())
        {
            return None;
        }
        // a Claude that exited since the last look must not have the event marked read for it
        if ob_fs::inbox::has_unread(meta, ws) && !alive() {
            return None;
        }
        // a wake during a login outage only fails again
        if ob_fs::login::expired(meta)
            || !ob_fs::inbox::has_unread(meta, ws)
            || (held && polls < CLOSE_POLLS && ob_fs::inbox::open_turn(meta, ws).is_some())
        {
        } else if let Some(events) = {
            // events held for a turn's end never read the state: the Stop hook may not have written it yet
            let state = (!held).then(|| read_state(meta, ws, now())).flatten();
            let route = match (held, state) {
                (true, _) => Route::TurnEnd,
                (false, Some(State::Busy)) => Route::ToolCall,
                (false, _) => Route::Wake,
            };
            // the first look of any other waiter races the hook it was spawned beside, which records the turn itself
            let may_start = turn_ended || polls > 0;
            // an idle agent's open turn was interrupted
            if may_start
                && route != Route::ToolCall
                && (state == Some(State::Idle) || ob_fs::inbox::open_turn(meta, ws).is_none())
            {
                start_turn();
            }

            ob_inbox::take_unread(
                meta,
                ws,
                ob_fs::inbox::Delivery {
                    limit: LIMIT,
                    now_ms: now(),
                    route: &|_| route,
                },
                pace,
            )
            .ok()?
        } {
            // a woken turn fires no prompt hook, so say here that it is working. Only the status is skipped under an open
            // question, or without the lock that keeps a newly asked one from being written over
            if let Some(_lock) = calls::lock(meta, ws)
                && open_question(meta, ws, now()).is_none()
            {
                drop(record_state(
                    meta,
                    ws,
                    State::Busy,
                    now(),
                    &Activity::default(),
                ));
            }

            unanswered::clear_on_ship(meta, ws, &events);

            return Some(format!("{HEADER}\n{events}"));
        }
        pace.pause(POLL);
        polls = polls.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// A clock whose every pause runs `on_pause` instead of sleeping.
    struct Fake<F: Fn()> {
        on_pause: F,
    }

    impl<F: Fn()> Pace for Fake<F> {
        fn now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
        }

        fn pause(&self, _span: Duration) {
            (self.on_pause)();
        }
    }

    fn run_wait(meta: &Path, alive: bool, pace: &impl Pace) -> Option<String> {
        let waiting = Waiter {
            meta,
            ws: "w1",
            own: 7,
            turn_ended: false,
            alive: &|| alive,
            now: &|| 2,
            start_turn: &|| {},
        };

        wait(&waiting, pace)
    }

    #[test]
    fn an_orchestration_tab_is_given_its_events() {
        let root = tempfile::tempdir().unwrap();
        let vars = |key: &str| match key {
            "OVERBRIDGE_ROOT" => Some(root.path().to_string_lossy().into_owned()),
            "OVERBRIDGE_TAB" => Some("@root".to_owned()),
            _ => None,
        };
        let env = Env::from_vars(&vars, root.path());
        fs::create_dir_all(env.meta().join("inbox")).unwrap();
        fs::write(
            ob_fs::inbox::path(&env.meta(), "@root"),
            r#"{"events":[{"id":"a","category":"info","priority":6,"atMs":1,"summary":"done"}]}"#,
        )
        .unwrap();
        let input = serde_json::json!({ "hook_event_name": "PostToolUse" });

        let got = context(&env, &input, 0, &ob_fs::SystemPace, 2);

        assert_eq!(got.as_deref(), Some(&*format!("{HEADER}\n[info] done")));
    }

    #[test]
    fn a_session_start_after_compaction_is_not_a_wake() {
        for (source, expected) in [("startup", "wake"), ("compact", "tool-call")] {
            let root = tempfile::tempdir().unwrap();
            let vars = |key: &str| match key {
                "OVERBRIDGE_ROOT" => Some(root.path().to_string_lossy().into_owned()),
                "OVERBRIDGE_TAB" => Some("@root".to_owned()),
                _ => None,
            };
            let env = Env::from_vars(&vars, root.path());
            fs::create_dir_all(env.meta().join("inbox")).unwrap();
            fs::write(
                ob_fs::inbox::path(&env.meta(), "@root"),
                r#"{"events":[{"id":"a","category":"info","priority":6,"atMs":1,"summary":"done"}]}"#,
            )
            .unwrap();
            let input = serde_json::json!({ "hook_event_name": "SessionStart", "source": source });

            context(&env, &input, 0, &ob_fs::SystemPace, 2);

            let events = ob_fs::inbox::read(&env.meta(), "@root");
            assert_eq!(events[0].route.as_deref(), Some(expected), "{source}");
        }
    }

    fn push(meta: &Path) {
        let event =
            r#"{"events":[{"id":"a","category":"info","priority":6,"atMs":1,"summary":"done"}]}"#;

        fs::write(ob_fs::inbox::path(meta, "w1"), event).unwrap();
    }

    #[test]
    fn returns_an_event_that_arrives_while_waiting() {
        let meta = tempfile::tempdir().unwrap();
        let pace = Fake {
            on_pause: || push(meta.path()),
        };

        let got = run_wait(meta.path(), true, &pace);

        assert_eq!(got.as_deref(), Some(&*format!("{HEADER}\n[info] done")));
    }

    #[test]
    fn holds_events_until_the_login_works_again() {
        let meta = tempfile::tempdir().unwrap();
        ob_fs::login::report(meta.path(), "w1").unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        push(meta.path());
        let pauses = std::cell::Cell::new(0);
        let pace = Fake {
            on_pause: || {
                pauses.set(pauses.get() + 1);
                fs::remove_dir_all(meta.path().join("login-expired")).unwrap();
            },
        };

        let got = run_wait(meta.path(), true, &pace);

        assert_eq!(got.as_deref(), Some(&*format!("{HEADER}\n[info] done")));
        assert_eq!(pauses.get(), 1);
    }

    #[test]
    fn leaves_events_unread_once_claude_is_gone() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        push(meta.path());
        let pace = Fake { on_pause: || {} };

        assert_eq!(run_wait(meta.path(), false, &pace), None);
        assert!(
            fs::read_to_string(ob_fs::inbox::path(meta.path(), "w1"))
                .is_ok_and(|text| !text.contains("readAtMs"))
        );
    }

    #[test]
    fn gives_way_to_a_newer_waiter() {
        let meta = tempfile::tempdir().unwrap();
        let pace = Fake {
            on_pause: || fs::write(meta.path().join("inbox/w1.waiter"), "8").unwrap(),
        };

        assert_eq!(run_wait(meta.path(), true, &pace), None);
    }

    #[test]
    fn leaves_the_event_unread_when_claude_exited_while_waiting() {
        let meta = tempfile::tempdir().unwrap();
        let alive = std::cell::Cell::new(true);
        let pace = Fake {
            on_pause: || {
                alive.set(false);
                push(meta.path());
            },
        };
        let waiting = Waiter {
            meta: meta.path(),
            ws: "w1",
            own: 7,
            turn_ended: false,
            alive: &|| alive.get(),
            now: &|| 2,
            start_turn: &|| {},
        };

        assert_eq!(wait(&waiting, &pace), None);
        assert!(ob_fs::inbox::has_unread(meta.path(), "w1"));
    }

    #[test]
    fn a_waiter_is_held_only_while_its_process_runs() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        fs::write(meta.path().join("inbox/w1.waiter"), "7").unwrap();

        assert_eq!(
            [
                held(meta.path(), "w1", &|pid| pid == 7),
                held(meta.path(), "w1", &|_| false),
                held(meta.path(), "w2", &|_| true),
            ],
            [true, false, false]
        );
    }

    #[test]
    fn a_waiter_records_how_the_event_reached_claude() {
        // a turn's end started it, state while it looks, whether the event is there at once
        let cases = [
            (true, State::Busy, true, "turn-end"),
            (true, State::Idle, false, "wake"),
            (false, State::Idle, true, "wake"),
            (false, State::Busy, true, "tool-call"),
        ];

        for (turn_ended, state, at_once, route) in cases {
            let meta = tempfile::tempdir().unwrap();
            fs::create_dir_all(meta.path().join("inbox")).unwrap();
            record_state(meta.path(), "w1", state, 2, &Activity::default()).unwrap();
            if at_once {
                push(meta.path());
            }
            let pace = Fake {
                on_pause: || push(meta.path()),
            };
            let waiting = Waiter {
                meta: meta.path(),
                ws: "w1",
                own: 7,
                turn_ended,
                alive: &|| true,
                now: &|| 2,
                start_turn: &|| {},
            };

            assert!(wait(&waiting, &pace).is_some());
            let got = ob_fs::inbox::read(meta.path(), "w1").remove(0).route;
            assert_eq!(got.as_deref(), Some(route));
        }
    }

    #[rstest]
    #[case::woken(State::Idle, r#"[{"at":1,"end":{}}]"#, 1)]
    #[case::woken_after_an_interrupted_turn(State::Idle, r#"[{"at":1}]"#, 1)]
    #[case::during_a_turn(State::Busy, r#"[{"at":1}]"#, 0)]
    fn a_waiter_starts_a_turn_only_for_a_wake(
        #[case] state: State,
        #[case] ring: &str,
        #[case] want: u32,
    ) {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        fs::create_dir_all(meta.path().join("turn")).unwrap();
        fs::write(meta.path().join("turn/w1.ring.json"), ring).unwrap();
        record_state(meta.path(), "w1", state, 2, &Activity::default()).unwrap();
        let started = std::cell::Cell::new(0_u32);
        let waiting = Waiter {
            meta: meta.path(),
            ws: "w1",
            own: 7,
            turn_ended: false,
            alive: &|| true,
            now: &|| 2,
            start_turn: &|| started.set(started.get().saturating_add(1)),
        };

        let arrives = || {
            if !ob_fs::inbox::has_unread(meta.path(), "w1") {
                push(meta.path());
            }
        };

        assert!(wait(&waiting, &Fake { on_pause: arrives }).is_some());
        assert_eq!(started.get(), want);
    }

    #[test]
    fn events_arriving_under_an_open_question_leave_it_asking() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        push(meta.path());
        let asking = Activity {
            tool: Some("AskUserQuestion"),
            ..Activity::default()
        };
        record_state(meta.path(), "w1", State::Waiting, 2, &asking).unwrap();
        let pace = Fake { on_pause: || {} };

        assert!(run_wait(meta.path(), true, &pace).is_some());
        assert_eq!(
            open_question(meta.path(), "w1", 2).as_deref(),
            Some("AskUserQuestion")
        );
    }

    #[test]
    fn a_woken_session_reads_as_busy() {
        let meta = tempfile::tempdir().unwrap();
        fs::create_dir_all(meta.path().join("inbox")).unwrap();
        push(meta.path());
        let pace = Fake { on_pause: || {} };

        assert!(run_wait(meta.path(), true, &pace).is_some());
        assert_eq!(read_state(meta.path(), "w1", 2), Some(State::Busy));
    }
}
