use super::*;
use serde_json::json;

fn records(items: &[Value]) -> Vec<Record> {
    items
        .iter()
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .collect()
}

fn summary(items: &[Value]) -> Value {
    let owned = records(items);
    let refs: Vec<&Record> = owned.iter().collect();
    fold(&refs, None).to_json()
}

fn claude(at: u64, event: &str, extra: &Value) -> Value {
    let mut v = json!({"kind": "claude", "at": at, "event": event});
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    v
}

#[test]
fn overlapping_calls_count_once_and_an_unfinished_turn_is_interrupted() {
    let call = |id: &str, label: Option<&str>| json!({"id": id, "tool": "Bash", "cls": "test", "label": label});
    let s = summary(&[
        claude(0, "UserPromptSubmit", &json!({"chars": 10})),
        claude(1000, "PreToolUse", &call("a", None)),
        claude(1500, "PreToolUse", &call("b", Some("bun test"))),
        claude(3000, "PostToolUse", &json!({"id": "b"})),
        claude(4000, "PostToolUse", &json!({"id": "a"})),
        claude(5000, "UserPromptSubmit", &json!({"chars": 30})),
        claude(6000, "Stop", &json!({})),
        claude(6000 + 1_800_001, "UserPromptSubmit", &json!({"auto": true})),
    ]);
    assert_eq!(s["interrupted"], 1);
    assert_eq!(s["toolMs"], 3000);
    assert_eq!(s["turns"], 1);
    assert_eq!(s["modelMs"], 0);
    assert_eq!(s["awayMs"], 1_800_001);
    assert_eq!(s["idleMs"], 0);
    assert_eq!(s["tools"], json!({"Bash": {"count": 2, "ms": 4500}}));
    assert_eq!(s["bash"], json!({"test": {"count": 2, "ms": 4500}}));
    assert_eq!(
        s["commands"].to_string(),
        r#"{"bun test":{"count":1,"ms":1500,"cls":"test","failed":0,"maxMs":1500,"ctx":0,"ctxN":0},"(test)":{"count":1,"ms":3000,"cls":"test","failed":0,"maxMs":3000,"ctx":0,"ctxN":0}}"#
    );
    assert_eq!(s["human"]["prompts"], 2);
    assert_eq!(s["human"]["auto"], 1);
}

#[test]
fn compaction_gaps_restart_on_a_new_conversation_and_a_declined_question_counts() {
    let s = summary(&[
        claude(1, "SessionStart", &json!({"source": "startup"})),
        claude(2, "PreCompact", &json!({"trigger": "manual"})),
        claude(3, "UserPromptSubmit", &json!({})),
        claude(
            4,
            "PreToolUse",
            &json!({"id": "q", "tool": "AskUserQuestion"}),
        ),
        claude(10, "PostToolUseFailure", &json!({"id": "q"})),
        claude(11, "Stop", &json!({})),
        claude(12, "PreCompact", &json!({"trigger": "auto"})),
        claude(13, "SessionStart", &json!({"source": "clear"})),
        claude(14, "PreCompact", &json!({})),
    ]);
    assert_eq!(
        s["compaction"],
        json!({"count": 3, "auto": 1, "manual": 1, "beforeSum": 0, "afterSum": 0, "measured": 0, "gapTurns": 1, "gaps": 1})
    );
    assert_eq!(s["sessions"], 2);
    assert_eq!(s["questions"], 1);
    assert_eq!(s["questionMs"], 6);
    assert_eq!(s["human"]["questionsAsked"], 1);
    assert_eq!(s["human"]["questionsDeclined"], 1);
    assert_eq!(s["toolFailures"], 1);
    assert_eq!(
        s["tools"],
        json!({"AskUserQuestion": {"count": 1, "ms": 0}})
    );
}

#[test]
fn a_group_keeps_its_three_newest_distinct_command_lines() {
    let run = |at: u64, full: &str, exit: u64, killed: bool| {
        json!({"kind": "check", "at": at, "repo": "r", "command": "just", "group": "check", "full": full,
               "cls": "test", "queuedMs": 5, "runMs": 100, "exit": exit, "killed": killed})
    };
    let s = summary(&[
        run(1, "a", 0, false),
        run(2, "b", 1, false),
        run(3, "a", 1, true),
        run(4, "c", 0, false),
        run(5, "d", 0, false),
    ]);
    assert_eq!(
        s["groups"]["check"],
        json!({"count": 5, "ms": 500, "failed": 1, "queuedMs": 25, "cls": "test", "maxMs": 100, "fulls": ["d", "c", "a"]})
    );
    assert_eq!(s["checks"]["test"]["failed"], 1);
}

#[test]
fn merging_sums_workspaces_and_keeps_the_first_seen_key_order() {
    let a = summary(&[
        claude(0, "UserPromptSubmit", &json!({})),
        claude(5, "Stop", &json!({})),
    ]);
    assert_eq!(a["turns"], 1);
    let one = fold(&[], None);
    let mut two = Summary::default();
    two.tools.entry("Read", Tally::default).bump(7.0);
    two.tools.entry("Bash", Tally::default).bump(1.0);
    let mut three = Summary::default();
    three.tools.entry("Bash", Tally::default).bump(2.0);
    three.tools.entry("Edit", Tally::default).bump(3.0);
    let merged = merge(&[&one, &two, &three]).to_json();
    assert_eq!(
        merged["tools"].to_string(),
        r#"{"Read":{"count":1,"ms":7},"Bash":{"count":2,"ms":3},"Edit":{"count":1,"ms":3}}"#
    );
}
