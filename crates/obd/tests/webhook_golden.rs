//! Golden cases in `proto/fixtures/webhook/cases.json` (the source of truth, edited by hand when the rule changes).
use std::collections::HashSet;

use obd::webhook::{
    self, Decide, DeliveryRing, WakeBatcher, decide, hint_from, precheck, verify_signature,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Res = Result<(), Box<dyn std::error::Error>>;

fn cases() -> Result<Value, serde_json::Error> {
    serde_json::from_str(include_str!("../../../proto/fixtures/webhook/cases.json"))
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("<not a string>")
}

fn int(value: &Value) -> i64 {
    value.as_i64().unwrap_or(i64::MIN)
}

#[test]
fn signatures_match_ts() -> Res {
    for item in cases()?["signature"].as_array().expect("list") {
        let header = item["header"].as_str();
        assert_eq!(
            verify_signature(
                text(&item["secret"]),
                text(&item["body"]).as_bytes(),
                header
            ),
            item["ok"].as_bool().expect("bool"),
            "{item}"
        );
    }
    Ok(())
}

#[test]
fn hints_match_ts_to_the_byte() -> Res {
    for item in cases()?["hint"].as_array().expect("list") {
        let got = hint_from(
            text(&item["event"]),
            &item["payload"],
            text(&item["delivery"]),
            int(&item["at"]),
        );
        let line = got
            .as_ref()
            .map_or_else(|| "null".to_owned(), webhook::Hint::line);
        assert_eq!(line, text(&item["line"]), "{item}");
    }
    Ok(())
}

/// Add `count` ids named `prefix` and the index to `ring`.
fn fill_ring(ring: &mut DeliveryRing, op: &Value, now: i64) {
    for index in 0..int(&op["count"]) {
        ring.add(&format!("{}{index}", text(&op["prefix"])), now);
    }
}

/// A hint callback that records the hint's line, or fails when `fails`.
fn record_hint(hints: &mut Vec<String>, fails: bool, hint: &webhook::Hint) -> Result<(), ()> {
    if fails {
        return Err(());
    }
    hints.push(hint.line());
    Ok(())
}

/// Let every live task due by `to` fire, soonest first, as the recorder's clock would.
fn fire_due(
    right: &mut WakeBatcher,
    tasks: &mut [(i64, bool)],
    fires: &mut Vec<i64>,
    t0: i64,
    to: i64,
) {
    while let Some((index, at)) = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| task.1 && task.0 <= to)
        .map(|(index, task)| (index, task.0))
        .min_by_key(|(_, at)| *at)
    {
        if let Some(task) = tasks.get_mut(index) {
            task.1 = false;
        }
        right.fired(at);
        fires.push(at.saturating_sub(t0));
    }
}

/// Poke the batcher, and schedule a task for the wait it asks for.
fn poke(right: &mut WakeBatcher, now: i64, tasks: &mut Vec<(i64, bool)>, schedules: &mut Vec<i64>) {
    if let Some(wait) = right.poke(now) {
        tasks.push((now.saturating_add(wait), true));
        schedules.push(wait);
    }
}

/// Dispose the batcher and kill every task it had scheduled.
fn dispose_all(right: &mut WakeBatcher, tasks: &mut [(i64, bool)]) {
    right.dispose();
    for task in tasks {
        task.1 = false;
    }
}

#[test]
fn the_replay_ring_matches_ts() -> Res {
    for stream in cases()?["ring"].as_array().expect("list") {
        let mut now = 1_000_000;
        let mut ring = DeliveryRing::from_json(&stream["initial"]);
        let mut has = Vec::new();
        for op in stream["ops"].as_array().expect("ops") {
            match text(&op["op"]) {
                "advance" => now += int(&op["ms"]),
                "add" => ring.add(text(&op["id"]), now),
                "fill" => fill_ring(&mut ring, op, now),
                _ => has.push(ring.has(text(&op["id"]), now)),
            }
        }
        let want: Vec<bool> = stream["has"]
            .as_array()
            .expect("has")
            .iter()
            .map(|right| right.as_bool().expect("bool"))
            .collect();
        assert_eq!(has, want, "{}", stream["name"]);
        let saved = ring.to_json(now);
        assert_eq!(saved, stream["saved"], "{}", stream["name"]);
        assert_eq!(
            saved.to_string(),
            text(&stream["savedText"]),
            "{}",
            stream["name"]
        );
    }
    Ok(())
}

#[test]
fn deliveries_match_ts() -> Res {
    for item in cases()?["delivery"].as_array().expect("list") {
        let name = text(&item["name"]);
        let events: HashSet<String> = item["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|err| text(err).to_owned())
            .collect();
        let max = usize::try_from(item["maxBytes"].as_u64().expect("max"))?;
        let secret = match text(&item["secret"]["kind"]) {
            "value" => Some(text(&item["secret"]["value"]).to_owned()),
            _ => None,
        };
        let hint_fails = text(&item["onHint"]) == "throws";
        let persist_kind = text(&item["persist"]);
        let mut now = 1_000_000;
        let mut ring = DeliveryRing::default();
        let mut hints: Vec<String> = Vec::new();
        let mut persisted = 0;
        let mut replies = Vec::new();

        for result in item["requests"].as_array().expect("requests") {
            now += result["advance"].as_i64().unwrap_or(0);
            let body = text(&result["body"]).as_bytes();
            let headers = &result["headers"];
            let reply = precheck(
                text(&result["method"]),
                text(&result["path"]),
                body.len(),
                max,
            )
            .unwrap_or_else(|| {
                let header = |count: &str| headers.get(count).map(|value| text(value).to_owned());
                let mut on_hint =
                    |headers: &webhook::Hint| record_hint(&mut hints, hint_fails, headers);
                let mut persist = |_: &mut DeliveryRing| persisted += 1;
                let mut entry = Decide {
                    ring: &mut ring,
                    now,
                    events: &events,
                    on_hint: &mut on_hint,
                    persist: (persist_kind != "none").then_some(&mut persist),
                };
                decide(secret.as_deref(), body, &header, &mut entry)
            });
            replies.push(json!({ "status": reply.status, "body": reply.body }));
        }

        assert_eq!(Value::Array(replies), item["replies"], "{name}");
        let want_hints: Vec<String> = item["hints"]
            .as_array()
            .expect("hints")
            .iter()
            .map(Value::to_string)
            .collect();
        assert_eq!(hints, want_hints, "{name}");
        assert_eq!(
            ring.to_json(now)
                .as_object()
                .expect("map")
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            item["ring"]
                .as_array()
                .expect("ring")
                .iter()
                .map(|key| text(key).to_owned())
                .collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(i64::from(persisted), int(&item["persisted"]), "{name}");
    }
    Ok(())
}

/// The wake batcher over a hand-moved clock and a task list, as the recorder drives `WakeBatcher`.
#[test]
fn the_wake_batcher_matches_ts() -> Res {
    for stream in cases()?["batcher"].as_array().expect("list") {
        let name = text(&stream["name"]);
        let t0 = 1_000_000;
        let mut now = t0;
        let mut right = match (stream["delayMs"].as_i64(), stream["minGapMs"].as_i64()) {
            (None, None) => WakeBatcher::default(),
            (item, guard) => WakeBatcher::new(item.unwrap_or(2_000), guard.unwrap_or(15_000)),
        };
        // (due, live)
        let mut tasks: Vec<(i64, bool)> = Vec::new();
        let mut schedules = Vec::new();
        let mut fires = Vec::new();

        for op in stream["ops"].as_array().expect("ops") {
            match text(&op["op"]) {
                "poke" => poke(&mut right, now, &mut tasks, &mut schedules),
                "dispose" => dispose_all(&mut right, &mut tasks),
                _ => {
                    let to = now + int(&op["ms"]);
                    fire_due(&mut right, &mut tasks, &mut fires, t0, to);
                    now = to;
                }
            }
        }
        assert_eq!(json!(schedules), stream["schedules"], "{name}");
        assert_eq!(json!(fires), stream["fires"], "{name}");
    }
    Ok(())
}
