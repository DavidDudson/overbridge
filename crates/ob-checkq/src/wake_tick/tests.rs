use pretty_assertions::assert_eq;
use serde_json::Value;

use super::*;

fn cases() -> Value {
    serde_json::from_str(include_str!("../../../../proto/fixtures/wake/cases.json"))
        .unwrap_or_default()
}

fn text(raw: &Value, key: &str) -> String {
    raw.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number(raw: &Value, key: &str) -> i64 {
    raw.get(key).and_then(Value::as_i64).unwrap_or_default()
}

fn pending(raw: &Value) -> Pending {
    Pending::from_value(&serde_json::json!({ "batches": raw }))
}

fn batches_of(raw: &Value) -> Vec<Batch> {
    pending(raw).batches
}

fn items<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
    doc.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

#[test]
fn event_text_and_ids_match_the_typescript() {
    let doc = cases();

    assert_eq!(items(&doc, "event").len(), 5);
    for case in items(&doc, "event") {
        let batches = batches_of(&case["batches"]);
        let path = text(case, "reportPath");

        assert_eq!(
            event_id(&batches),
            text(case, "id"),
            "{}",
            text(case, "name")
        );
        assert_eq!(
            report(&batches),
            text(case, "report"),
            "{}",
            text(case, "name")
        );
        assert_eq!(
            prompt(&batches, &path, "overbridge watch:"),
            text(case, "prompt"),
            "{}",
            text(case, "name")
        );
        assert_eq!(
            summary(&batches),
            text(case, "summary"),
            "{}",
            text(case, "name")
        );
    }
}

#[test]
fn steps_match_the_typescript() {
    let doc = cases();

    assert_eq!(items(&doc, "step").len(), 14);
    for case in items(&doc, "step") {
        let input = &case["input"];
        let flag = |key: &str| input.get(key).and_then(Value::as_bool).unwrap_or_default();
        let facts = Facts {
            queued: Queued {
                ready: flag("ready"),
                pending: flag("pending"),
            },
            seat: Seat {
                ordinary: flag("ordinary"),
                focused: flag("focused"),
            },
            ice: if flag("iceboxedForChecks") {
                Ice::ForChecks
            } else if flag("iceboxedOtherwise") {
                Ice::Otherwise
            } else {
                Ice::No
            },
            agent_busy: flag("agentBusy"),
            resting_ms: input.get("restingMs").and_then(Value::as_i64),
            icebox_after_minutes: number(input, "iceboxAfterMinutes"),
        };

        assert_eq!(step(&facts).as_str(), text(case, "step"), "{input}");
    }
}

#[test]
fn a_run_no_holder_has_is_lost_after_two_minutes() {
    let doc = cases();
    let sweep = &doc["sweep"];

    assert!(!batches_of(&sweep["file"]["batches"]).is_empty());
    let live: Vec<String> = items(sweep, "live")
        .iter()
        .filter_map(|word| word.as_str().map(str::to_owned))
        .collect();
    let got = sweep_lost(
        &pending(&sweep["file"]["batches"]),
        &|check: &Check| live.contains(&check.command),
        number(sweep, "now"),
    );

    assert_eq!(
        got.to_value(),
        pending(&sweep["result"]["batches"]).to_value()
    );
}

#[test]
fn delivered_entries_leave_and_a_late_one_stays() {
    let doc = cases();
    let case = &doc["delivered"];
    let file = pending(&case["file"]["batches"]);

    assert!(!file.batches.is_empty());
    let got = without_delivered(&file, &batches_of(&case["delivered"]));
    let ready: Vec<String> = ready_batches(&file)
        .into_iter()
        .map(|batch| batch.id)
        .collect();
    let want: Vec<String> = items(case, "ready")
        .iter()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();

    assert_eq!(
        got.to_value(),
        pending(&case["result"]["batches"]).to_value()
    );
    assert_eq!(ready, want);
}

#[test]
fn outcomes_follow_the_exit_code() {
    let doc = cases();

    assert_eq!(items(&doc, "outcome").len(), 7);
    for case in items(&doc, "outcome") {
        assert_eq!(
            Outcome::of_exit(number(case, "exit")).as_str(),
            text(case, "outcome")
        );
    }
}

#[test]
fn refused_deliveries_back_off_up_to_fifteen_minutes() {
    let gaps: Vec<u64> = (1..=8).map(retry_gap_ms).collect();

    assert_eq!(
        gaps,
        vec![
            30_000, 60_000, 120_000, 240_000, 480_000, 900_000, 900_000, 900_000
        ]
    );
}

#[test]
fn an_entry_is_pending_until_it_has_a_result() {
    let entry = |result: Option<Settled>| Entry {
        check: Check {
            repo: "a".into(),
            command: "c".into(),
            stamp: "s".into(),
            pass_dir: String::new(),
        },
        result,
        missing_since_ms: None,
    };
    let done = Settled {
        exit: 0,
        outcome: Outcome::Passed,
        tail: String::new(),
        ended_at_ms: 1,
    };
    let file = Pending {
        batches: vec![Batch {
            id: "b".into(),
            created_at_ms: 1,
            entries: vec![entry(None), entry(Some(done))],
        }],
    };

    assert_eq!(pending_entries(&file).len(), 1);
}
