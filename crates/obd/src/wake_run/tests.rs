use ob_automation::{AutomationSection, Outcome as Logged, Query};
use ob_checkq::wake::{Entry, Settled};
use pretty_assertions::assert_eq;
use serde_json::json;
use std::collections::BTreeMap;

use super::*;

struct World {
    live: bool,
    agent: AgentView,
    pane: bool,
}

impl WakeWorld for World {
    fn live(&self, _ws: &str, _check: &Check) -> bool {
        self.live
    }
    fn agent(&self, _ws: &str) -> AgentView {
        self.agent
    }
    fn pane_open(&self, _ws: &str) -> bool {
        self.pane
    }
    fn focused(&self) -> Option<String> {
        None
    }
}

#[derive(Default)]
struct Acts {
    refuse: bool,
    calls: Vec<String>,
}

impl WakeActs for Acts {
    fn report(&mut self, ws: &str, _batches: &[Batch]) -> Result<String, Refusal> {
        self.calls.push(format!("report {ws}"));
        Ok("/r.txt".to_owned())
    }
    fn deliver(&mut self, ws: &str, prompt: &str) -> Result<String, Refusal> {
        self.calls.push(format!("deliver {ws}: {prompt}"));
        if self.refuse {
            Err("tmux refused".to_owned().into())
        } else {
            Ok(format!("sent to {ws}"))
        }
    }
    fn icebox(&mut self, ws: &str, next: &str) -> Result<(), Refusal> {
        self.calls.push(format!("icebox {ws}: {next}"));
        Ok(())
    }
}

const IDLE: AgentView = AgentView {
    turn: Turn::Over,
    at_ms: Some(0),
};

fn check() -> Check {
    Check {
        repo: "r".into(),
        command: "vitest".into(),
        stamp: "s".into(),
        pass_dir: String::new(),
    }
}

fn batch(done: bool) -> Batch {
    let result = done.then(|| Settled {
        exit: 0,
        outcome: Outcome::Passed,
        tail: String::new(),
        ended_at_ms: 1,
    });

    Batch {
        id: "100-1".into(),
        created_at_ms: 100,
        entries: vec![Entry {
            check: check(),
            result,
            missing_since_ms: None,
        }],
    }
}

fn state(ws: &serde_json::Value) -> State {
    serde_json::from_value(json!({ "version": 1, "workspaces": { "w": ws } })).expect("state")
}

/// A Claude with no open pane, so its results are delivered by reopening its tab.
fn closed() -> World {
    World {
        pane: false,
        ..open()
    }
}

fn plain() -> State {
    state(&json!({ "repos": {} }))
}

fn run(meta: &Path, st: &State, now_ms: i64, world: &World, acts: &mut Acts) -> WakeReport {
    let never = |_: &Workspace| false;
    let log = Log::new(meta, AutomationSection::default());
    let tick = Tick {
        log: &log,
        meta,
        state: st,
        config: WakeConfig {
            enabled: true,
            icebox_after_minutes: 10,
        },
        now_ms,
        marker: "overbridge watch:",
        removing: &never,
    };

    wake_tick(&tick, world, acts)
}

fn open() -> World {
    World {
        live: true,
        agent: IDLE,
        pane: true,
    }
}

fn seed(meta: &Path, done: bool) {
    assert!(wake::update(meta, "w", |_| Pending {
        batches: vec![batch(done)]
    }));
}

fn left(meta: &Path) -> usize {
    wake::read(meta, "w").batches.len()
}

#[test]
fn finished_results_are_stored_delivered_and_marked_read() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let mut acts = Acts::default();
    let got = run(dir.path(), &plain(), 5_000, &closed(), &mut acts);
    let events = inbox::read(dir.path(), "w");

    assert_eq!(got.delivered, vec!["w".to_owned()]);
    assert_eq!(acts.calls.len(), 2);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].read_at_ms, Some(5_000));
    assert_eq!(events[0].route.as_deref(), Some("wake"));
    assert_eq!(events[0].summary, "queued checks finished: 1/1 passed");
    assert_eq!(events[0].sender.as_deref(), Some("check-queue"));
    assert_eq!(left(dir.path()), 0);

    let noted = Log::new(dir.path(), AutomationSection::default()).page(&Query::default());
    assert_eq!(
        noted
            .entries
            .iter()
            .map(|entry| (entry.action.as_str(), entry.outcome, entry.reason.as_str()))
            .collect::<Vec<_>>(),
        [("check-wake", Logged::Done, "delivered check results")]
    );
}

#[test]
fn results_stored_by_a_killed_obd_are_still_delivered_once() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let stored = event_of(&[batch(true)], Some("/r.txt"), 1_000);
    assert!(inbox::update(dir.path(), "w", &SystemPace, |_| vec![
        stored
    ]));
    let mut acts = Acts::default();
    let got = run(dir.path(), &plain(), 5_000, &closed(), &mut acts);
    let events = inbox::read(dir.path(), "w");

    assert_eq!(got.delivered, vec!["w".to_owned()]);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].read_at_ms, Some(5_000));
    assert_eq!(left(dir.path()), 0);
}

#[test]
fn results_read_and_then_trimmed_are_not_delivered_again() {
    let dir = tempfile::tempdir().expect("tmp");
    let id = rules::event_id(&[batch(true)]);
    std::fs::create_dir_all(dir.path().join("inbox")).expect("inbox");
    std::fs::write(
        inbox::path(dir.path(), "w"),
        json!({ "events": [], "trimmed": { "count": 1, "ids": [id] } }).to_string(),
    )
    .expect("seed");
    seed(dir.path(), true);
    let mut acts = Acts::default();

    run(dir.path(), &plain(), 5_000, &closed(), &mut acts);

    assert_eq!(acts.calls, Vec::<String>::new());
    assert_eq!(left(dir.path()), 0);
}

#[test]
fn a_failed_check_opens_one_ci_task_and_a_passed_one_none() {
    for (exit, outcome, titles) in [
        (0, Outcome::Passed, vec![]),
        (
            1,
            Outcome::Failed,
            vec!["fix the failed check in r: vitest"],
        ),
    ] {
        let dir = tempfile::tempdir().expect("tmp");
        std::fs::write(
            dir.path().join("state.json"),
            r#"{"version":1,"workspaces":{"w":{}}}"#,
        )
        .expect("state");
        let mut done = batch(true);
        done.entries[0].result = Some(Settled {
            exit,
            outcome,
            tail: String::new(),
            ended_at_ms: 1,
        });
        assert!(wake::update(dir.path(), "w", |_| Pending {
            batches: vec![done.clone()]
        }));

        run(dir.path(), &plain(), 1_000, &open(), &mut Acts::default());

        let got =
            ob_inbox::change_tasks(dir.path(), "w", &SystemPace, 0, |tasks| Ok(tasks.clone()))
                .expect("tasks");
        assert_eq!(
            got.iter()
                .map(|task| task.title.as_str())
                .collect::<Vec<_>>(),
            titles
        );
    }
}

#[test]
fn a_live_claude_gets_the_results_in_its_inbox_only() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let mut acts = Acts::default();
    let got = run(
        dir.path(),
        &state(&json!({ "repos": {} })),
        5_000,
        &open(),
        &mut acts,
    );
    let events = inbox::read(dir.path(), "w");

    assert_eq!(got.delivered, vec!["w".to_owned()]);
    assert_eq!(acts.calls, vec!["report w".to_owned()]);
    assert_eq!(events[0].read_at_ms, None);
    assert_eq!(left(dir.path()), 0);
}

#[test]
fn a_refusal_is_raised_once_then_backs_off_on_disk() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = plain();
    let mut acts = Acts {
        refuse: true,
        ..Acts::default()
    };

    let first = run(dir.path(), &st, 1_000, &closed(), &mut acts);
    let same = run(dir.path(), &st, 2_000, &closed(), &mut acts);
    let later = run(dir.path(), &st, 31_000, &closed(), &mut acts);
    let tries = acts
        .calls
        .iter()
        .filter(|call| call.starts_with("deliver"))
        .count();
    let event = &inbox::read(dir.path(), "w")[0];

    assert_eq!(
        first.logs,
        vec!["check wake for w: tmux refused".to_owned()]
    );
    assert_eq!((same.logs.len(), later.logs.len()), (0, 0));
    assert_eq!(tries, 2);
    assert_eq!((event.attempts, event.retry_at_ms), (Some(2), Some(91_000)));
    assert_eq!(left(dir.path()), 1);
}

#[test]
fn eight_refusals_give_up_and_the_event_stays_unread() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = plain();
    let mut acts = Acts {
        refuse: true,
        ..Acts::default()
    };
    let mut now = 1_000;

    for gap in [
        30_000, 60_000, 120_000, 240_000, 480_000, 900_000, 900_000, 0,
    ] {
        drop(run(dir.path(), &st, now, &closed(), &mut acts));
        now += gap;
    }
    let event = &inbox::read(dir.path(), "w")[0];

    assert_eq!(
        (event.attempts, event.read_at_ms.is_none()),
        (Some(8), true)
    );
    assert!(event.gave_up_at_ms.is_some());
    assert_eq!(left(dir.path()), 0);
}

#[test]
fn a_busy_agent_waits_and_clears_a_refusal_streak() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = state(&json!({ "repos": {} }));
    let mut acts = Acts {
        refuse: true,
        ..Acts::default()
    };
    let busy = World {
        agent: AgentView {
            turn: Turn::Running,
            ..IDLE
        },
        ..open()
    };

    drop(run(dir.path(), &st, 1_000, &open(), &mut acts));
    let got = run(dir.path(), &st, 2_000, &busy, &mut acts);

    assert_eq!(got, WakeReport::default());
    assert_eq!(inbox::read(dir.path(), "w")[0].retry_at_ms, None);
}

#[test]
fn an_iceboxed_workspaces_results_go_to_its_inbox_and_nothing_is_typed() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = state(&json!({ "repos": {}, "iceboxed": { "since": "t", "reason": "check-wait" } }));
    let mut acts = Acts::default();
    let got = run(dir.path(), &st, 5_000, &open(), &mut acts);

    assert_eq!(got.delivered, vec!["w".to_owned()]);
    assert_eq!(acts.calls, vec!["report w".to_owned()]);
    assert_eq!(left(dir.path()), 0);
    assert_eq!(inbox::waking(dir.path(), "w").len(), 1);
}

#[test]
fn an_idle_workspace_with_queued_checks_is_iceboxed() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), false);
    let mut acts = Acts::default();
    let got = run(
        dir.path(),
        &state(&json!({ "repos": {} })),
        700_000,
        &open(),
        &mut acts,
    );

    assert_eq!(got.iceboxed, vec!["w".to_owned()]);
    assert_eq!(
        acts.calls,
        vec!["icebox w: its queued checks are still waiting (r: vitest). overbridge thaws it with their results when they end".to_owned()]
    );
}

#[test]
fn a_run_nobody_holds_is_lost_after_two_minutes_and_then_delivered() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), false);
    let st = state(&json!({ "repos": {} }));
    let gone = World {
        live: false,
        ..open()
    };
    let mut acts = Acts::default();

    drop(run(dir.path(), &st, 1_000, &gone, &mut acts));
    let got = run(dir.path(), &st, 121_000, &gone, &mut acts);

    assert_eq!(got.delivered, vec!["w".to_owned()]);
    assert_eq!(
        inbox::read(dir.path(), "w")[0].summary,
        "queued checks finished: 0/1 passed. Not passed: lost `vitest`"
    );
}

#[test]
fn a_workspace_that_is_gone_drops_its_wake_file() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = State {
        workspaces: BTreeMap::new(),
        ..state(&json!({ "repos": {} }))
    };
    let got = run(dir.path(), &st, 1_000, &open(), &mut Acts::default());

    assert_eq!(got.logs, vec!["check wake for w: dropped 0 queued checks and their results. It is no longer a workspace".to_owned()]);
    assert_eq!(left(dir.path()), 0);
}

#[test]
fn an_hour_of_refusals_gives_up_before_the_eighth() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), true);
    let st = plain();
    let mut acts = Acts {
        refuse: true,
        ..Acts::default()
    };

    for now in [1_000, 901_000, 1_801_000, 2_701_000, 3_601_000] {
        drop(run(dir.path(), &st, now, &closed(), &mut acts));
    }

    assert_eq!(inbox::read(dir.path(), "w")[0].attempts, Some(5));
    assert_eq!(left(dir.path()), 0);
}

fn in_state(state: &AgentState) -> World {
    World {
        agent: AgentView {
            turn: Turn::of(Some(state)),
            ..IDLE
        },
        ..open()
    }
}

#[test]
fn only_a_turn_in_progress_holds_back_results() {
    for (agent, delivered) in [
        (AgentState::Bg, vec!["w"]),
        (AgentState::Done, vec!["w"]),
        (AgentState::Busy, vec![]),
        (AgentState::Waiting, vec![]),
    ] {
        let dir = tempfile::tempdir().expect("tmp");
        seed(dir.path(), true);

        let got = run(
            dir.path(),
            &plain(),
            5_000,
            &in_state(&agent),
            &mut Acts::default(),
        );

        assert_eq!(got.delivered, delivered, "{agent:?}");
        assert_eq!(
            inbox::read(dir.path(), "w").len(),
            delivered.len(),
            "{agent:?}"
        );
    }
}

#[test]
fn a_workspace_with_a_background_shell_is_not_iceboxed() {
    let dir = tempfile::tempdir().expect("tmp");
    seed(dir.path(), false);
    let mut acts = Acts::default();

    let got = run(
        dir.path(),
        &plain(),
        700_000,
        &in_state(&AgentState::Bg),
        &mut acts,
    );

    assert_eq!(got, WakeReport::default());
    assert_eq!(acts.calls, Vec::<String>::new());
}
