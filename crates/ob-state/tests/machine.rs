//! Transition and card tests: real scenarios, literal expectations.

#![cfg(test)]

use ob_state::{
    Agent, Blocker, Card, CheckEvent, Ci, CiEvent, Event, GhEvent, Hook, Illegal, MarkEvent, Merge,
    Override, PendingKind, Phase, PhaseEvent, PhaseSet, Registry, ReviewRun, State, UserEvent,
    Watch, WatchEvent, card, step,
};
use pretty_assertions::assert_eq;

type Shown = (String, Vec<String>);

fn run(events: &[Event]) -> Result<State, Illegal> {
    events
        .iter()
        .try_fold(State::default(), |state, event| step(&state, event, 1_000))
}

fn card_of(events: &[Event]) -> Result<Card, Illegal> {
    Ok(card(&run(events)?, &Registry::default()))
}

fn texts(shown: &Card) -> Shown {
    (
        shown.headline.text.clone(),
        shown.chips.iter().map(|chip| chip.text.clone()).collect(),
    )
}

const fn start() -> Event {
    Event::Hook(Hook::SessionStart)
}

fn working(action: Option<&str>) -> Event {
    Event::Hook(Hook::Working {
        action: action.map(str::to_owned),
    })
}

const fn opened() -> Event {
    Event::Gh(GhEvent::PrOpened { draft: false })
}

const fn ci(event: CiEvent) -> Event {
    Event::Gh(GhEvent::Ci(event))
}

const fn gh(event: GhEvent) -> Event {
    Event::Gh(event)
}

const fn watched() -> Event {
    Event::Watch(WatchEvent::Enrolled)
}

fn want(headline: &str, chips: &[&str]) -> Shown {
    (
        headline.to_owned(),
        chips.iter().map(|chip| (*chip).to_owned()).collect(),
    )
}

type Scenario = (&'static str, Vec<Event>, Shown);

/// What the agent's own work and the local checks show.
fn agent_and_check_scenarios() -> Vec<Scenario> {
    let comment = Event::Mark(MarkEvent::Set {
        kind: PendingKind::CommentApproval,
        count: 1,
        detail: None,
    });
    let queued = Event::Check(CheckEvent::Queued { ahead: 1 });
    let started = Event::Check(CheckEvent::Started {
        group: Some("lint".to_owned()),
    });
    let failed = Event::Check(CheckEvent::Failed {
        group: Some("lint".to_owned()),
    });
    vec![
        (
            "plan approval pending",
            vec![
                start(),
                working(None),
                Event::Hook(Hook::Blocked { on: Blocker::Plan }),
            ],
            want("plan to approve", &[]),
        ),
        (
            "working with a comment awaiting approval",
            vec![
                start(),
                working(Some("Edit")),
                Event::Phase(PhaseEvent::Set(PhaseSet::Implementing)),
                comment,
            ],
            want("1 comment to approve", &["working · implement:Edit"]),
        ),
        (
            "check queued",
            vec![start(), queued.clone()],
            want("check queued · 2nd", &["agent idle"]),
        ),
        (
            "check running",
            vec![start(), queued.clone(), started.clone()],
            want("waiting on checks · lint", &["agent idle"]),
        ),
        (
            "check failed with the agent gone",
            vec![start(), queued.clone(), started.clone(), failed.clone()],
            want("stuck · check failed · lint", &["agent idle"]),
        ),
        (
            "queued check call with changes requested",
            vec![
                start(),
                working(Some("checking:lint")),
                opened(),
                gh(GhEvent::ChangesRequested),
                queued.clone(),
            ],
            want("check queued · 2nd", &["changes requested"]),
        ),
        (
            "check failed with the agent fixing",
            vec![start(), working(None), queued, started, failed],
            want("working · check:fix", &["check failing · lint"]),
        ),
    ]
}

/// What the pull request, CI, the reviewer and the watch show.
fn pr_scenarios() -> Vec<Scenario> {
    let exhausted = Event::Watch(WatchEvent::Exhausted {
        what: "conflict".to_owned(),
    });
    vec![
        (
            "CI running while the agent is idle",
            vec![
                start(),
                opened(),
                ci(CiEvent::Running { done: 3, total: 8 }),
                watched(),
            ],
            want("CI running · 3/8", &["watching", "agent idle"]),
        ),
        (
            "waiting on the reviewer",
            vec![
                start(),
                opened(),
                ci(CiEvent::Green),
                gh(GhEvent::ReviewRequested {
                    who: Some("alice".to_owned()),
                }),
                watched(),
            ],
            want(
                "awaiting reviewer · alice",
                &["watching", "agent idle", "CI green"],
            ),
        ),
        (
            "changes requested, agent working",
            vec![
                start(),
                working(None),
                opened(),
                gh(GhEvent::ChangesRequested),
            ],
            want("working", &["changes requested"]),
        ),
        (
            "changes requested, agent idle",
            vec![start(), opened(), gh(GhEvent::ChangesRequested), watched()],
            want("changes requested", &["watching", "agent idle"]),
        ),
        (
            "conflict, agent idle",
            vec![
                start(),
                opened(),
                gh(GhEvent::Conflicted),
                watched(),
                Event::Watch(WatchEvent::Nudged),
            ],
            want("conflict", &["watching", "agent idle"]),
        ),
        (
            "conflict the watch gave up on",
            vec![
                start(),
                opened(),
                gh(GhEvent::Conflicted),
                watched(),
                exhausted,
            ],
            want("stuck · conflict", &["conflict", "agent idle"]),
        ),
        (
            "merged and watching",
            vec![
                start(),
                opened(),
                ci(CiEvent::Green),
                gh(GhEvent::Approved),
                gh(GhEvent::Mergeable),
                gh(GhEvent::Merged),
                watched(),
                gh(GhEvent::Layers { open: 2 }),
            ],
            want("merged", &["watching", "agent idle", "2 layers open"]),
        ),
    ]
}

/// A CI failure, a conflict or requested changes while a check, CI or a background shell is under way.
fn under_way_scenarios() -> Vec<Scenario> {
    vec![
        (
            "changes requested while CI runs",
            vec![
                start(),
                opened(),
                gh(GhEvent::ChangesRequested),
                ci(CiEvent::Running { done: 1, total: 2 }),
            ],
            want("CI running · 1/2", &["agent idle", "changes requested"]),
        ),
        (
            "conflict while CI runs",
            vec![
                start(),
                opened(),
                gh(GhEvent::Conflicted),
                ci(CiEvent::Running { done: 1, total: 2 }),
            ],
            want("CI running · 1/2", &["conflict", "agent idle"]),
        ),
        (
            "conflict while CI is queued",
            vec![
                start(),
                opened(),
                gh(GhEvent::Conflicted),
                ci(CiEvent::Queued),
            ],
            want("CI queued", &["conflict", "agent idle"]),
        ),
        (
            "CI failed while a local check is queued",
            vec![
                start(),
                opened(),
                ci(CiEvent::Failed { failing: vec![] }),
                Event::Check(CheckEvent::Queued { ahead: 0 }),
            ],
            want("check queued", &["CI failing", "agent idle"]),
        ),
        (
            "CI failed while a local check runs",
            vec![
                start(),
                opened(),
                ci(CiEvent::Failed { failing: vec![] }),
                Event::Check(CheckEvent::Queued { ahead: 0 }),
                Event::Check(CheckEvent::Started { group: None }),
            ],
            want("waiting on checks", &["CI failing", "agent idle"]),
        ),
        (
            "conflict with background tasks",
            vec![
                start(),
                opened(),
                gh(GhEvent::Conflicted),
                Event::Hook(Hook::Background),
            ],
            want("background tasks", &["conflict"]),
        ),
    ]
}

#[test]
fn scenarios_read_as_designed() -> Result<(), Illegal> {
    let table = agent_and_check_scenarios()
        .into_iter()
        .chain(pr_scenarios())
        .chain(under_way_scenarios());

    for (name, events, expected) in table {
        assert_eq!(texts(&card_of(&events)?), expected, "{name}");
    }

    Ok(())
}

#[test]
fn a_blocked_agent_leads_with_the_specific_reason() -> Result<(), Illegal> {
    let shown = card_of(&[
        start(),
        working(None),
        Event::Hook(Hook::Blocked {
            on: Blocker::Permission,
        }),
    ])?;

    assert_eq!(shown.headline.key, "pending.permission");
    assert_eq!(shown.headline.glyph, "Hand");

    Ok(())
}

#[test]
fn several_pending_items_lead_by_kind_and_stay_visible() -> Result<(), Illegal> {
    let shown = card_of(&[
        start(),
        Event::Mark(MarkEvent::Set {
            kind: PendingKind::Request,
            count: 2,
            detail: None,
        }),
        Event::Mark(MarkEvent::Set {
            kind: PendingKind::CommentApproval,
            count: 1,
            detail: None,
        }),
        Event::Mark(MarkEvent::Set {
            kind: PendingKind::ReviewToRead,
            count: 1,
            detail: None,
        }),
    ])?;

    assert_eq!(
        texts(&shown),
        want(
            "2 requests to answer",
            &["1 comment to approve", "review ready to read", "agent idle"]
        )
    );

    Ok(())
}

#[test]
fn a_hook_stop_after_a_failed_check_makes_it_stuck_and_a_new_run_clears_it() -> Result<(), Illegal>
{
    let failed = [
        start(),
        working(None),
        Event::Check(CheckEvent::Queued { ahead: 0 }),
        Event::Check(CheckEvent::Started {
            group: Some("lint".to_owned()),
        }),
        Event::Check(CheckEvent::Failed {
            group: Some("lint".to_owned()),
        }),
    ];
    let working_state = run(&failed)?;

    assert_eq!(working_state.pending.len(), 0, "the agent is fixing it");

    let stopped = step(&working_state, &Event::Hook(Hook::Stopped), 2_000)?;

    assert_eq!(
        stopped.pending.len(),
        1,
        "the agent stopped with the check red"
    );

    let rerun = step(
        &stopped,
        &Event::Check(CheckEvent::Queued { ahead: 0 }),
        3_000,
    )?;

    assert_eq!(rerun.pending.len(), 0, "a new run is on its way");

    Ok(())
}

#[test]
fn a_passing_check_returns_to_the_phase_it_interrupted_and_blocks_phase_changes_meanwhile()
-> Result<(), Illegal> {
    let reviewing = run(&[start(), Event::Phase(PhaseEvent::Set(PhaseSet::MobReview))])?;
    let queued = step(
        &reviewing,
        &Event::Check(CheckEvent::Queued { ahead: 0 }),
        1,
    )?;
    let refused = step(
        &queued,
        &Event::Phase(PhaseEvent::Set(PhaseSet::Implementing)),
        2,
    );
    let running = step(
        &queued,
        &Event::Check(CheckEvent::Started { group: None }),
        2,
    )?;
    let passed = step(&running, &Event::Check(CheckEvent::Passed), 3)?;

    assert_eq!(
        refused.err().map(|why| why.reason),
        Some("a check is in flight")
    );
    assert_eq!(
        passed.phase,
        Phase::MobReview {
            run: ReviewRun::Running
        }
    );

    Ok(())
}

#[test]
fn a_merged_pr_forgets_its_ci_failure_and_a_pause_forgets_a_stuck_watch() -> Result<(), Illegal> {
    let merged = run(&[
        start(),
        opened(),
        ci(CiEvent::Failed {
            failing: vec!["lint".to_owned()],
        }),
        gh(GhEvent::Merged),
    ])?;
    let paused = run(&[
        start(),
        watched(),
        Event::Watch(WatchEvent::Exhausted {
            what: "conflict".to_owned(),
        }),
        Event::Watch(WatchEvent::Paused),
    ])?;

    assert_eq!((merged.ci, merged.merge), (Ci::None, Merge::Merged));
    assert_eq!((paused.pending.len(), paused.watch), (0, Watch::Paused));

    Ok(())
}

#[test]
fn a_watch_failure_that_says_check_failed_is_still_the_watchs_to_clear() -> Result<(), Illegal> {
    let stuck = run(&[
        start(),
        watched(),
        Event::Watch(WatchEvent::Exhausted {
            what: "check failed on CI".to_owned(),
        }),
    ])?;
    let resolved = step(
        &stuck,
        &Event::User(UserEvent::Resolved {
            kind: PendingKind::StuckFailure,
        }),
        5,
    )?;

    assert_eq!(resolved.pending.len(), 0);

    Ok(())
}

#[test]
fn a_repeated_permission_prompt_keeps_its_age() -> Result<(), Illegal> {
    let first = run(&[
        start(),
        Event::Hook(Hook::Blocked {
            on: Blocker::Permission,
        }),
    ])?;
    let again = step(
        &first,
        &Event::Hook(Hook::Blocked {
            on: Blocker::Permission,
        }),
        9_999,
    )?;
    let since = |state: &State| {
        state
            .pending
            .get(&PendingKind::Permission)
            .map(|item| item.since)
    };

    assert_eq!(since(&again), since(&first));

    Ok(())
}

#[test]
fn the_hook_matrix_allows_exactly_these_events() {
    let events = [
        Hook::SessionStart,
        Hook::Working { action: None },
        Hook::Stopped,
        Hook::Blocked {
            on: Blocker::Question,
        },
        Hook::Resumed,
        Hook::Background,
        Hook::SessionEnd { unsaved: false },
    ];
    let rows = [
        (Agent::NoSession, "YYnnnnY"),
        (Agent::Idle, "YYYYnYY"),
        (Agent::Working { action: None }, "YYYYnYY"),
        (Agent::Background, "YYYYnYY"),
        (Agent::Blocked { on: Blocker::Plan }, "YnYYYnY"),
        (Agent::Ended { unsaved: false }, "Ynnnnnn"),
    ];

    for (agent, allowed) in rows {
        let state = State {
            agent: agent.clone(),
            ..State::default()
        };
        let got: String = events
            .iter()
            .map(|event| {
                if step(&state, &Event::Hook(event.clone()), 1).is_ok() {
                    'Y'
                } else {
                    'n'
                }
            })
            .collect();

        assert_eq!(got, allowed, "from {agent:?}");
    }
}

#[test]
fn illegal_events_are_refused_and_leave_the_state_alone() -> Result<(), Illegal> {
    let idle = run(&[start()])?;
    let pr = run(&[start(), opened()])?;
    let drafted = run(&[start(), Event::Gh(GhEvent::PrOpened { draft: true })])?;
    let table: Vec<(&str, &State, Event, &str)> = vec![
        (
            "a start with no queue",
            &idle,
            Event::Check(CheckEvent::Started { group: None }),
            "no check is queued",
        ),
        (
            "a pass with nothing running",
            &idle,
            Event::Check(CheckEvent::Passed),
            "no check is running",
        ),
        ("CI with no PR", &idle, ci(CiEvent::Green), "no open PR"),
        ("a second PR", &pr, opened(), "a PR is already open"),
        (
            "a draft reviewer",
            &drafted,
            gh(GhEvent::ReviewRequested { who: None }),
            "a draft has no reviewers",
        ),
        (
            "a nudge with no watch",
            &idle,
            Event::Watch(WatchEvent::Nudged),
            "not watching",
        ),
        (
            "a permission mark",
            &idle,
            Event::Mark(MarkEvent::Set {
                kind: PendingKind::Permission,
                count: 1,
                detail: None,
            }),
            "this kind is not set by a mark",
        ),
        (
            "resolving a hook kind",
            &idle,
            Event::User(UserEvent::Resolved {
                kind: PendingKind::Permission,
            }),
            "the hook resolves this kind",
        ),
        (
            "resolving nothing",
            &idle,
            Event::User(UserEvent::Resolved {
                kind: PendingKind::Request,
            }),
            "nothing of this kind is pending",
        ),
        (
            "review findings with no panel",
            &idle,
            Event::Phase(PhaseEvent::ReviewFindings { count: 2 }),
            "no review panel is running",
        ),
    ];

    for (name, state, event, reason) in table {
        let refused = step(state, &event, 1).expect_err(name);

        assert_eq!(refused.reason, reason, "{name}");
    }

    Ok(())
}

#[test]
fn resolving_a_mark_removes_it() -> Result<(), Illegal> {
    let marked = run(&[Event::Mark(MarkEvent::Set {
        kind: PendingKind::Request,
        count: 1,
        detail: None,
    })])?;
    let after = step(
        &marked,
        &Event::User(UserEvent::Resolved {
            kind: PendingKind::Request,
        }),
        5,
    )?;

    assert_eq!(after.pending.len(), 0);

    Ok(())
}

#[test]
fn a_row_override_changes_the_look_and_unknown_keys_are_reported() -> Result<(), Illegal> {
    let mut registry = Registry::default();
    let unknown = registry.apply(&[
        Override {
            key: "rest.idle".to_owned(),
            label: Some("quiet".to_owned()),
            color: Some("dim".to_owned()),
            ..Override::default()
        },
        Override {
            key: "no.such".to_owned(),
            ..Override::default()
        },
    ]);
    let shown = card(&run(&[start()])?, &registry);

    assert_eq!(unknown, vec!["no.such".to_owned()]);
    assert_eq!(
        (shown.headline.text.as_str(), shown.headline.color.as_str()),
        ("quiet", "dim")
    );

    Ok(())
}

#[test]
fn state_round_trips_as_json() -> Result<(), Box<dyn std::error::Error>> {
    let state = run(&[
        start(),
        working(Some("Edit")),
        opened(),
        gh(GhEvent::ChangesRequested),
    ])?;
    let text = serde_json::to_string(&state)?;

    assert_eq!(
        text,
        r#"{"agent":{"working":{"action":"Edit"}},"phase":"none","ci":"none","review":"changes-requested","merge":"open","watch":"off","pending":{},"layersOpen":0}"#
    );
    assert_eq!(serde_json::from_str::<State>(&text)?, state);

    Ok(())
}
