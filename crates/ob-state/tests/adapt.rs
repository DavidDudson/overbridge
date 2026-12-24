//! The adapters: recorded history replays to the same cards the live facts give.

use ob_state::{Card, Facts, Registry, card, derive, replay};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const SESSION: &str = include_str!("fixtures/session.jsonl");

fn lines_until(last_at: u64) -> Vec<Value> {
    SESSION
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record.get("at").and_then(Value::as_u64) <= Some(last_at))
        .collect()
}

type Shown = (String, Vec<String>);

fn texts(shown: &Card) -> Shown {
    (
        shown.headline.text.clone(),
        shown.chips.iter().map(|chip| chip.text.clone()).collect(),
    )
}

fn want(headline: &str, chips: &[&str]) -> Shown {
    (
        headline.to_owned(),
        chips.iter().map(|chip| (*chip).to_owned()).collect(),
    )
}

#[test]
fn a_recorded_session_replays_to_these_cards() {
    let table = [
        (4_000, want("plan to approve", &[])),
        (4_500, want("plan to approve", &[])),
        (10_000, want("burning tokens · implement:Edit", &[])),
        (
            20_000,
            want("burning tokens · check:fix:Edit", &["check failing · lint"]),
        ),
        (21_000, want("stuck · check failed · lint", &["agent idle"])),
        (
            22_000,
            want("burning tokens · check:fix", &["check failing · lint"]),
        ),
        (30_000, want("burning tokens · implement", &[])),
        (31_000, want("agent idle", &[])),
    ];

    for (until, expected) in table {
        let replayed = replay(&lines_until(until));

        assert_eq!(
            texts(&card(&replayed.state, &Registry::default())),
            expected,
            "at {until}"
        );
        assert_eq!(replayed.illegal, vec![], "at {until}: nothing refused");
    }
}

#[test]
fn a_tool_call_while_blocked_is_ignored_like_the_hook_does() {
    let replayed = replay(&lines_until(4_500));

    assert_eq!(replayed.state.pending.len(), 1, "still waiting on the plan");
}

#[test]
fn replay_orders_by_time_not_by_line() {
    let mut lines = lines_until(4_000);
    lines.reverse();

    assert_eq!(replay(&lines), replay(&lines_until(4_000)));
}

fn facts(value: &Value) -> Result<Facts, serde_json::Error> {
    serde_json::from_value(value.clone())
}

fn shown(value: &Value) -> Result<Shown, serde_json::Error> {
    Ok(texts(&card(
        &derive(&facts(value)?, 1_000).state,
        &Registry::default(),
    )))
}

#[test]
fn live_facts_read_as_designed() -> Result<(), serde_json::Error> {
    let table = [
        (
            "plan approval",
            json!({"agent": {"state": "waiting", "tool": "ExitPlanMode"}}),
            want("plan to approve", &[]),
        ),
        (
            "working with a check queued",
            json!({"agent": {"state": "busy"}, "checks": [{"status": "queued", "ahead": 2}]}),
            want("burning tokens · check", &["check queued · 3rd"]),
        ),
        (
            "CI running while idle",
            json!({"agent": {"state": "done"}, "pr": {"state": "OPEN", "ci": "pending", "done": 3, "total": 8}, "watch": {"mark": "watching"}}),
            want("CI running · 3/8", &["watching", "agent idle"]),
        ),
        (
            "waiting on the reviewer",
            json!({"agent": {"state": "done"}, "pr": {"state": "OPEN", "ci": "success", "decision": "REVIEW_REQUIRED", "reviewer": "alice"}, "watch": {"mark": "watching"}}),
            want(
                "awaiting reviewer · alice",
                &["watching", "agent idle", "CI green"],
            ),
        ),
        (
            "merged and watching",
            json!({"agent": {"state": "idle"}, "pr": {"state": "MERGED"}, "watch": {"mark": "watching"}, "layersOpen": 2}),
            want("merged", &["watching", "agent idle", "2 layers open"]),
        ),
        (
            "a conflict the watch gave up on",
            json!({"agent": {"state": "idle"}, "pr": {"state": "OPEN", "mergeable": "CONFLICTING"}, "watch": {"mark": "stuck", "what": "merge conflict"}}),
            want("stuck · merge conflict", &["conflict", "agent idle"]),
        ),
        (
            "working with a comment awaiting approval",
            json!({"agent": {"state": "busy", "action": "Edit"}, "phase": {"phase": "implement"}, "marks": {"comments": 1}}),
            want("1 comment to approve", &["burning tokens · implement:Edit"]),
        ),
        (
            "busy but only waiting on a check call",
            json!({"agent": {"state": "busy", "action": "checking:lint"}}),
            want("waiting on checks · lint", &[]),
        ),
        (
            "busy on a check call that is still queued",
            json!({"agent": {"state": "busy", "action": "checking:lint"}, "checks": [{"status": "queued", "ahead": 2}]}),
            want("check queued · 3rd", &[]),
        ),
        ("an empty workspace", json!({}), want("no session", &[])),
    ];

    for (name, value, expected) in table {
        assert_eq!(shown(&value)?, expected, "{name}");
    }

    Ok(())
}

#[test]
fn deriving_twice_gives_the_same_state_and_refusals_are_reported() -> Result<(), serde_json::Error>
{
    let value = json!({"agent": {"state": "idle"}, "pr": {"state": "OPEN", "draft": true, "decision": "REVIEW_REQUIRED"}});
    let first = derive(&facts(&value)?, 5);

    assert_eq!(first, derive(&facts(&value)?, 5));
    assert_eq!(first.illegal.len(), 1, "a draft has no reviewers");

    Ok(())
}
