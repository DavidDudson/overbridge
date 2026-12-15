//! Parity with the TypeScript watch rules: `proto/fixtures/watch/cases.json` is recorded from `src/watch.ts`, `src/nudge.ts`,
//! `src/ci-hold.ts`, `src/main-red.ts`, `src/block-pr.ts` and `src/stamp.ts` by `tools/record-watch-fixtures.ts`
//! (`test/watch-fixtures.test.ts` fails when it drifts), so every expected value here is one the TypeScript rules produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::BTreeMap;

use ob_gh::GhItem;
use ob_proto::state::{BlockSeen, NudgeRecord, PrBlocker, WatchEntry, WatchFired};
use ob_watch::{
    BlockRead, CheckContext, DraftHold, Holder, MainBreak, MainCandidate, MainRole, Need,
    NudgeLayer, NudgeSettings, PrFacts, TaskLayer, Trigger, TriggerGate, decide_nudge,
    draft_hold_of, duplicates_of, failing_checks, fails_only_with_main, is_due, main_red_query,
    manual_triggers, mark_fired, need_hash, needs_of, nudge_message, parse_main_red,
    parse_pr_blocker, pr_block_verdict, prompt_for, rearm_fired, record_sent, route_main_fix,
    triggers_for, without_main_only,
};
use pretty_assertions::assert_eq;
use regress::Regex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

const KEYS: [&str; 18] = [
    "draftHold",
    "onlyWithMain",
    "needs",
    "hash",
    "failing",
    "decide",
    "sent",
    "message",
    "route",
    "duplicates",
    "triggers",
    "rearm",
    "manual",
    "prompt",
    "verdict",
    "parseBlocker",
    "mainRed",
    "due",
];

fn cases() -> Value {
    let v: Value = serde_json::from_str(include_str!("../../../proto/fixtures/watch/cases.json"))
        .expect("cases.json parses");
    for key in KEYS {
        let empty = match &v[key] {
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.values().all(|l| l.as_array().is_some_and(Vec::is_empty)),
            _ => true,
        };
        assert!(!empty, "{key} has no cases");
    }
    v
}

/// JSON as JS would print it: whole numbers are one kind, and an absent field is a missing one.
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().expect("a finite number")),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        Value::Object(o) => Value::Object(
            o.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, norm(v)))
                .collect::<Map<_, _>>(),
        ),
        other => other,
    }
}

fn ser<T: Serialize>(v: &T) -> Value {
    norm(serde_json::to_value(v).expect("serialises"))
}

fn de<T: DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"))
}

fn list(v: &Value) -> &Vec<Value> {
    v.as_array().expect("a list")
}

fn text(v: &Value) -> Option<&str> {
    v.as_str()
}

#[test]
fn draft_hold() {
    for c in list(&cases()["draftHold"]) {
        let i = &c["input"];
        let got = draft_hold_of(
            i["draft"].as_bool().expect("draft"),
            text(&i["headPushedAt"]),
            i["nowMs"].as_u64().expect("nowMs"),
            i["holdHours"].as_i64().expect("holdHours"),
        );
        assert_eq!(ser(&got), norm(c["hold"].clone()), "{i}");
    }
}

#[test]
fn only_with_main() {
    for c in list(&cases()["onlyWithMain"]) {
        let i = &c["input"];
        let got = fails_only_with_main(
            &de::<Vec<String>>(&i["failing"]),
            i["checksCut"].as_bool().expect("checksCut"),
            &de::<Vec<String>>(&i["main"]),
        );
        assert_eq!(json!(got), c["only"], "{i}");
    }
}

#[test]
fn needs_and_what_is_kept() {
    for c in list(&cases()["needs"]) {
        let i = &c["input"];
        let row: PrFacts = de(&i["row"]);
        let main: Option<MainBreak> = de(&i["main"]);
        let got = needs_of(&row, main.as_ref(), de::<DraftHold>(&i["draft"]));
        assert_eq!(ser(&got), norm(c["needs"].clone()), "{i}");
        let kept = without_main_only(
            &got,
            row.failing.as_deref().unwrap_or(&[]),
            row.checks_cut,
            main.as_ref(),
        );
        assert_eq!(ser(&kept), norm(c["kept"].clone()), "{i}");
    }
}

#[test]
fn need_set_hash() {
    for c in list(&cases()["hash"]) {
        let per_pr: Vec<(u64, Vec<Need>)> = list(&c["input"])
            .iter()
            .map(|p| (p["pr"].as_u64().expect("pr"), de(&p["needs"])))
            .collect();
        assert_eq!(json!(need_hash(&per_pr)), c["hash"], "{}", c["input"]);
    }
}

#[test]
fn failing_check_names() {
    for c in list(&cases()["failing"]) {
        let contexts: Vec<CheckContext> = de(&c["input"]);
        assert_eq!(ser(&failing_checks(&contexts)), norm(c["failing"].clone()));
    }
}

#[test]
fn nudge_decisions() {
    for c in list(&cases()["decide"]) {
        let i = &c["input"];
        let record: Option<NudgeRecord> = de(&i["record"]);
        let got = decide_nudge(
            record.as_ref(),
            text(&i["hash"]).expect("hash"),
            i["nowMs"].as_u64().expect("nowMs"),
            de::<NudgeSettings>(&i["settings"]),
        );
        assert_eq!(ser(&got), norm(c["decision"].clone()), "{i}");
    }
}

#[test]
fn records_after_sending() {
    for c in list(&cases()["sent"]) {
        let i = &c["input"];
        let record: Option<NudgeRecord> = de(&i["record"]);
        let got = record_sent(
            record.as_ref(),
            text(&i["hash"]).expect("hash"),
            text(&i["nowIso"]).expect("nowIso"),
        );
        assert_eq!(ser(&got), norm(c["record"].clone()), "{i}");
    }
}

#[test]
fn nudge_messages() {
    for c in list(&cases()["message"]) {
        let i = &c["input"];
        let layers: Vec<NudgeLayer> = de(&i["layers"]);
        let main: Option<MainRole> = de(&i["main"]);
        assert_eq!(
            json!(nudge_message(&layers, main.as_ref())),
            c["message"],
            "{i}"
        );
    }
}

#[test]
fn main_fix_routing() {
    for c in list(&cases()["route"]) {
        let i = &c["input"];
        let candidates: Vec<MainCandidate> = de(&i["candidates"]);
        let got = route_main_fix(&candidates, text(&i["previous"]));
        assert_eq!(json!(got), c["ws"], "{i}");
    }
}

#[test]
fn duplicate_holders() {
    for c in list(&cases()["duplicates"]) {
        let holders: Vec<Holder> = de(&c["input"]);
        assert_eq!(ser(&duplicates_of(&holders)), norm(c["duplicates"].clone()));
    }
}

fn bots(v: &Value) -> Vec<Regex> {
    list(v)
        .iter()
        .map(|b| {
            Regex::with_flags(
                text(&b["source"]).expect("source"),
                text(&b["flags"]).expect("flags"),
            )
            .expect("a bot pattern")
        })
        .collect()
}

#[test]
fn triggers_and_what_firing_them_records() {
    for c in list(&cases()["triggers"]) {
        let i = &c["input"];
        let entry: WatchEntry = de(&i["entry"]);
        let got = triggers_for(
            &entry,
            &de(&i["row"]),
            &bots(&i["bots"]),
            &de::<TriggerGate>(&i["gate"]),
        );
        assert_eq!(ser(&got), norm(c["triggers"].clone()), "{i}");
        let fired = mark_fired(&entry, &got, "2026-12-15T00:00:00.000Z");
        assert_eq!(ser(&fired), norm(c["fired"].clone()), "{i}");
    }
}

#[test]
fn rearming() {
    for c in list(&cases()["rearm"]) {
        let i = &c["input"];
        let fired: WatchFired = de(&i["fired"]);
        let got = rearm_fired(Some(&fired), text(&i["ci"]), i["botThreads"].as_u64());
        assert_eq!(json!(got.is_some()), c["changed"], "{i}");
        assert_eq!(ser(&got.unwrap_or(fired)), norm(c["fired"].clone()), "{i}");
    }
}

#[test]
fn manual_wakes() {
    for c in list(&cases()["manual"]) {
        let row: PrFacts = de(&c["input"]);
        assert_eq!(
            ser(&manual_triggers(&row)),
            norm(c["triggers"].clone()),
            "{}",
            c["input"]
        );
    }
}

#[test]
fn prompts() {
    for c in list(&cases()["prompt"]) {
        let i = &c["input"];
        let triggers: Vec<Trigger> = de(&i["triggers"]);
        let layer: Option<TaskLayer> = de(&i["layer"]);
        let got = prompt_for(
            &triggers,
            text(&i["url"]).expect("url"),
            text(&i["digest"]),
            layer.as_ref(),
        );
        assert_eq!(json!(got), c["prompt"], "{i}");
    }
}

#[test]
fn block_verdicts() {
    for c in list(&cases()["verdict"]) {
        let i = &c["input"];
        let blocker: PrBlocker = de(&i["onPr"]);
        let seen: Option<BlockSeen> = de(&i["seen"]);
        let item: Option<GhItem> = i["read"].get("item").map(de);
        let read = match text(&i["read"]["kind"]).expect("kind") {
            "unread" => BlockRead::Unread,
            "missing" => BlockRead::Missing,
            _ => BlockRead::Item(item.as_ref().expect("an item")),
        };
        let got = pr_block_verdict(&blocker, seen.as_ref(), read);
        assert_eq!(ser(&got), norm(c["decision"].clone()), "{i}");
    }
}

#[test]
fn block_references() {
    for c in list(&cases()["parseBlocker"]) {
        let got = parse_pr_blocker(text(&c["ref"]).expect("ref"));
        assert_eq!(ser(&got), norm(c["blocker"].clone()), "{}", c["ref"]);
    }
}

#[test]
fn main_red_queries() {
    for c in list(&cases()["mainRed"]["query"]) {
        let slugs: Vec<String> = de(&c["slugs"]);
        assert_eq!(json!(main_red_query(&slugs)), c["query"], "{slugs:?}");
    }
}

#[test]
fn main_red_replies() {
    for c in list(&cases()["mainRed"]["parse"]) {
        let slugs: Vec<String> = de(&c["slugs"]);
        let out = text(&c["out"]).expect("out");
        match parse_main_red(out, &slugs) {
            Ok(red) => {
                assert_eq!(ser::<BTreeMap<_, _>>(&red), norm(c["red"].clone()), "{out}");
            }
            Err(e) => assert_eq!(json!(e.to_string()), c["error"], "{out}"),
        }
    }
}

#[test]
fn throttle() {
    for c in list(&cases()["due"]) {
        let i = &c["input"];
        let got = is_due(
            i["at"].as_u64(),
            i["now"].as_u64().expect("now"),
            i["intervalMs"].as_u64().expect("interval"),
        );
        assert_eq!(json!(got), c["due"], "{i}");
    }
}
