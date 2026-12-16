//! Golden cases in `proto/fixtures/webhook/cases.json` (the source of truth, edited by hand when the rule changes).
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::HashSet;

use obd::webhook::{
    Decide, DeliveryRing, WakeBatcher, WebhookHint, decide, hint_from, precheck, verify_signature,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn cases() -> Value {
    serde_json::from_str(include_str!("../../../proto/fixtures/webhook/cases.json"))
        .expect("cases.json parses")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn int(value: &Value) -> i64 {
    value.as_i64().expect("an integer")
}

#[test]
fn signatures_match_ts() {
    for item in cases()["signature"].as_array().expect("list") {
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
}

#[test]
fn hints_match_ts_to_the_byte() {
    for item in cases()["hint"].as_array().expect("list") {
        let got = hint_from(
            text(&item["event"]),
            &item["payload"],
            text(&item["delivery"]),
            int(&item["at"]),
        );
        let line = got
            .as_ref()
            .map_or_else(|| "null".to_owned(), WebhookHint::line);
        assert_eq!(line, text(&item["line"]), "{item}");
    }
}

#[test]
fn the_replay_ring_matches_ts() {
    for stream in cases()["ring"].as_array().expect("list") {
        let mut now = 1_000_000;
        let mut ring = DeliveryRing::from_json(&stream["initial"]);
        let mut has = Vec::new();
        for op in stream["ops"].as_array().expect("ops") {
            match text(&op["op"]) {
                "advance" => now += int(&op["ms"]),
                "add" => ring.add(text(&op["id"]), now),
                "fill" => {
                    for index in 0..int(&op["count"]) {
                        ring.add(&format!("{}{index}", text(&op["prefix"])), now);
                    }
                }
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
}

#[test]
fn deliveries_match_ts() {
    for item in cases()["delivery"].as_array().expect("list") {
        let name = text(&item["name"]);
        let events: HashSet<String> = item["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|err| text(err).to_owned())
            .collect();
        let max = item["maxBytes"].as_u64().expect("max") as usize;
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
            let reply = precheck(
                text(&result["method"]),
                text(&result["path"]),
                body.len(),
                max,
            )
            .unwrap_or_else(|| {
                let header = |count: &str| {
                    result["headers"]
                        .get(count)
                        .map(|value| text(value).to_owned())
                };
                let mut on_hint = |headers: &WebhookHint| {
                    if hint_fails {
                        return Err(());
                    }
                    hints.push(headers.line());
                    Ok(())
                };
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
}

/// The wake batcher over a hand-moved clock and a task list, as the recorder drives `WakeBatcher`.
#[test]
fn the_wake_batcher_matches_ts() {
    for stream in cases()["batcher"].as_array().expect("list") {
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
                "poke" => {
                    if let Some(wait) = right.poke(now) {
                        tasks.push((now + wait, true));
                        schedules.push(wait);
                    }
                }
                "dispose" => {
                    right.dispose();
                    for task in &mut tasks {
                        task.1 = false;
                    }
                }
                _ => {
                    let to = now + int(&op["ms"]);
                    while let Some(index) = (0..tasks.len())
                        .filter(|index| tasks[*index].1 && tasks[*index].0 <= to)
                        .min_by_key(|index| tasks[*index].0)
                    {
                        tasks[index].1 = false;
                        now = tasks[index].0;
                        right.fired(now);
                        fires.push(now - t0);
                    }
                    now = to;
                }
            }
        }
        assert_eq!(json!(schedules), stream["schedules"], "{name}");
        assert_eq!(json!(fires), stream["fires"], "{name}");
    }
}
