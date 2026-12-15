//! Parity with the TypeScript receiver: `proto/fixtures/webhook/cases.json` is recorded from `src/webhook.ts` by
//! `tools/record-webhook-fixtures.ts` (`test/webhook-fixtures.test.ts` fails when it drifts), so every expected value here is one
//! the TS code produced.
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

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn int(v: &Value) -> i64 {
    v.as_i64().expect("an integer")
}

#[test]
fn signatures_match_ts() {
    for c in cases()["signature"].as_array().expect("list") {
        let header = c["header"].as_str();
        assert_eq!(
            verify_signature(text(&c["secret"]), text(&c["body"]).as_bytes(), header),
            c["ok"].as_bool().expect("bool"),
            "{c}"
        );
    }
}

#[test]
fn hints_match_ts_to_the_byte() {
    for c in cases()["hint"].as_array().expect("list") {
        let got = hint_from(
            text(&c["event"]),
            &c["payload"],
            text(&c["delivery"]),
            int(&c["at"]),
        );
        let line = got
            .as_ref()
            .map_or_else(|| "null".to_owned(), WebhookHint::line);
        assert_eq!(line, text(&c["line"]), "{c}");
    }
}

#[test]
fn the_replay_ring_matches_ts() {
    for s in cases()["ring"].as_array().expect("list") {
        let mut now = 1_000_000;
        let mut ring = DeliveryRing::from_json(&s["initial"]);
        let mut has = Vec::new();
        for op in s["ops"].as_array().expect("ops") {
            match text(&op["op"]) {
                "advance" => now += int(&op["ms"]),
                "add" => ring.add(text(&op["id"]), now),
                "fill" => {
                    for i in 0..int(&op["count"]) {
                        ring.add(&format!("{}{i}", text(&op["prefix"])), now);
                    }
                }
                _ => has.push(ring.has(text(&op["id"]), now)),
            }
        }
        let want: Vec<bool> = s["has"]
            .as_array()
            .expect("has")
            .iter()
            .map(|b| b.as_bool().expect("bool"))
            .collect();
        assert_eq!(has, want, "{}", s["name"]);
        let saved = ring.to_json(now);
        assert_eq!(saved, s["saved"], "{}", s["name"]);
        assert_eq!(saved.to_string(), text(&s["savedText"]), "{}", s["name"]);
    }
}

#[test]
fn deliveries_match_ts() {
    for c in cases()["delivery"].as_array().expect("list") {
        let name = text(&c["name"]);
        let events: HashSet<String> = c["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|e| text(e).to_owned())
            .collect();
        let max = c["maxBytes"].as_u64().expect("max") as usize;
        let secret = match text(&c["secret"]["kind"]) {
            "value" => Some(text(&c["secret"]["value"]).to_owned()),
            _ => None,
        };
        let hint_fails = text(&c["onHint"]) == "throws";
        let persist_kind = text(&c["persist"]);
        let mut now = 1_000_000;
        let mut ring = DeliveryRing::default();
        let mut hints: Vec<String> = Vec::new();
        let mut persisted = 0;
        let mut replies = Vec::new();

        for r in c["requests"].as_array().expect("requests") {
            now += r["advance"].as_i64().unwrap_or(0);
            let body = text(&r["body"]).as_bytes();
            let reply = precheck(text(&r["method"]), text(&r["path"]), body.len(), max)
                .unwrap_or_else(|| {
                    let header = |n: &str| r["headers"].get(n).map(|v| text(v).to_owned());
                    let mut on_hint = |h: &WebhookHint| {
                        if hint_fails {
                            return Err(());
                        }
                        hints.push(h.line());
                        Ok(())
                    };
                    let mut persist = |_: &mut DeliveryRing| persisted += 1;
                    let mut d = Decide {
                        ring: &mut ring,
                        now,
                        events: &events,
                        on_hint: &mut on_hint,
                        persist: (persist_kind != "none").then_some(&mut persist),
                    };
                    decide(secret.as_deref(), body, &header, &mut d)
                });
            replies.push(json!({ "status": reply.status, "body": reply.body }));
        }

        assert_eq!(Value::Array(replies), c["replies"], "{name}");
        let want_hints: Vec<String> = c["hints"]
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
            c["ring"]
                .as_array()
                .expect("ring")
                .iter()
                .map(|k| text(k).to_owned())
                .collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(i64::from(persisted), int(&c["persisted"]), "{name}");
    }
}

/// The wake batcher over a hand-moved clock and a task list, as the recorder drives `WakeBatcher`.
#[test]
fn the_wake_batcher_matches_ts() {
    for s in cases()["batcher"].as_array().expect("list") {
        let name = text(&s["name"]);
        let t0 = 1_000_000;
        let mut now = t0;
        let mut b = match (s["delayMs"].as_i64(), s["minGapMs"].as_i64()) {
            (None, None) => WakeBatcher::default(),
            (d, g) => WakeBatcher::new(d.unwrap_or(2_000), g.unwrap_or(15_000)),
        };
        // (due, live)
        let mut tasks: Vec<(i64, bool)> = Vec::new();
        let mut schedules = Vec::new();
        let mut fires = Vec::new();

        for op in s["ops"].as_array().expect("ops") {
            match text(&op["op"]) {
                "poke" => {
                    if let Some(wait) = b.poke(now) {
                        tasks.push((now + wait, true));
                        schedules.push(wait);
                    }
                }
                "dispose" => {
                    b.dispose();
                    for task in &mut tasks {
                        task.1 = false;
                    }
                }
                _ => {
                    let to = now + int(&op["ms"]);
                    while let Some(i) = (0..tasks.len())
                        .filter(|i| tasks[*i].1 && tasks[*i].0 <= to)
                        .min_by_key(|i| tasks[*i].0)
                    {
                        tasks[i].1 = false;
                        now = tasks[i].0;
                        b.fired(now);
                        fires.push(now - t0);
                    }
                    now = to;
                }
            }
        }
        assert_eq!(json!(schedules), s["schedules"], "{name}");
        assert_eq!(json!(fires), s["fires"], "{name}");
    }
}
