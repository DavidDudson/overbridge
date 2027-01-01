//! Golden cases in `proto/fixtures/watch/cases.json`, edited by hand when the rule changes.
use std::collections::BTreeMap;
use std::error::Error;

use ob_forge::ForgeItem;
use ob_proto::state::{BlockSeen, NudgeRecord, PrBlocker, WatchEntry, WatchFired};
use ob_watch::{
    BlockRead, CheckContext, DraftHold, Holder, MainBreak, MainCandidate, MainRole, Need,
    NudgeLayer, NudgeSettings, PrFacts, TaskLayer, Trigger, TriggerGate, decide_nudge,
    draft_hold_of, duplicates_of, failing_checks, fails_only_with_main, is_due, main_red_query,
    manual_triggers, mark_sent, need_hash, needs_of, nudge_message, parse_main_red,
    parse_pr_blocker, pr_block_verdict, prompt_for, rearm_fired, record_sent, route_main_fix,
    triggers_for, without_main_only,
};
use pretty_assertions::assert_eq;
use regress::Regex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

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

type Res<T> = Result<T, Box<dyn Error>>;

fn cases() -> Res<Value> {
    let doc: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/watch/cases.json"))?;
    for key in KEYS {
        let empty = match doc.get(key) {
            Some(Value::Array(array)) => array.is_empty(),
            Some(Value::Object(obj)) => obj
                .values()
                .all(|entry| entry.as_array().is_some_and(Vec::is_empty)),
            None | Some(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => true,
        };
        assert!(!empty, "{key} has no cases");
    }
    Ok(doc)
}

/// JSON as JS prints it: whole numbers are one kind, and an absent field is a missing one.
fn norm(doc: Value) -> Value {
    match doc {
        Value::Number(num) => num
            .as_f64()
            .map_or(Value::Number(num), |float| json!(float)),
        Value::Array(array) => Value::Array(array.into_iter().map(norm).collect()),
        Value::Object(obj) => Value::Object(
            obj.into_iter()
                .filter(|(_, doc)| !doc.is_null())
                .map(|(key, doc)| (key, norm(doc)))
                .collect::<Map<_, _>>(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    }
}

fn ser<Item: Serialize>(doc: &Item) -> Res<Value> {
    Ok(norm(serde_json::to_value(doc)?))
}

fn de<Item: DeserializeOwned>(doc: &Value) -> Res<Item> {
    serde_json::from_value(doc.clone()).map_err(|err| format!("{err}: {doc}").into())
}

fn list(doc: &Value) -> Res<&Vec<Value>> {
    doc.as_array()
        .ok_or_else(|| format!("not a list: {doc}").into())
}

fn text(doc: &Value) -> Option<&str> {
    doc.as_str()
}

#[test]
fn draft_hold() -> Res<()> {
    for case in list(&cases()?["draftHold"])? {
        let input = &case["input"];
        let got = draft_hold_of(
            input["draft"].as_bool().expect("draft"),
            text(&input["headPushedAt"]),
            input["nowMs"].as_u64().expect("nowMs"),
            input["holdHours"].as_i64().expect("holdHours"),
        );
        assert_eq!(ser(&got)?, norm(case["hold"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn only_with_main() -> Res<()> {
    for case in list(&cases()?["onlyWithMain"])? {
        let input = &case["input"];
        let got = fails_only_with_main(
            &de::<Vec<String>>(&input["failing"])?,
            input["checksCut"].as_bool().expect("checksCut"),
            &de::<Vec<String>>(&input["main"])?,
        );
        assert_eq!(json!(got), case["only"], "{input}");
    }
    Ok(())
}

#[test]
fn needs_and_what_is_kept() -> Res<()> {
    for case in list(&cases()?["needs"])? {
        let input = &case["input"];
        let row: PrFacts = de(&input["row"])?;
        let main: Option<MainBreak> = de(&input["main"])?;
        let got = needs_of(&row, main.as_ref(), de::<DraftHold>(&input["draft"])?);
        assert_eq!(ser(&got)?, norm(case["needs"].clone()), "{input}");
        let kept = without_main_only(
            &got,
            row.failing.as_deref().unwrap_or(&[]),
            row.checks_cut,
            main.as_ref(),
        );
        assert_eq!(ser(&kept)?, norm(case["kept"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn need_set_hash() -> Res<()> {
    for case in list(&cases()?["hash"])? {
        let per_pr = list(&case["input"])?
            .iter()
            .map(|pr| Ok((pr["pr"].as_u64().ok_or("pr")?, de(&pr["needs"])?)))
            .collect::<Res<Vec<(u64, Vec<Need>)>>>()?;
        assert_eq!(json!(need_hash(&per_pr)), case["hash"], "{}", case["input"]);
    }
    Ok(())
}

#[test]
fn failing_check_names() -> Res<()> {
    for case in list(&cases()?["failing"])? {
        let contexts: Vec<CheckContext> = de(&case["input"])?;
        assert_eq!(
            ser(&failing_checks(BOTS, &contexts))?,
            norm(case["failing"].clone())
        );
    }
    Ok(())
}

#[test]
fn nudge_decisions() -> Res<()> {
    for case in list(&cases()?["decide"])? {
        let input = &case["input"];
        let record: Option<NudgeRecord> = de(&input["record"])?;
        let got = decide_nudge(
            record.as_ref(),
            text(&input["hash"]).expect("hash"),
            input["nowMs"].as_u64().expect("nowMs"),
            de::<NudgeSettings>(&input["settings"])?,
        );
        assert_eq!(ser(&got)?, norm(case["decision"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn records_after_sending() -> Res<()> {
    for case in list(&cases()?["sent"])? {
        let input = &case["input"];
        let record: Option<NudgeRecord> = de(&input["record"])?;
        let got = record_sent(
            record.as_ref(),
            text(&input["hash"]).expect("hash"),
            text(&input["nowIso"]).expect("nowIso"),
        );
        assert_eq!(ser(&got)?, norm(case["record"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn nudge_messages() -> Res<()> {
    for case in list(&cases()?["message"])? {
        let input = &case["input"];
        let layers: Vec<NudgeLayer> = de(&input["layers"])?;
        let main: Option<MainRole> = de(&input["main"])?;
        assert_eq!(
            json!(nudge_message(&layers, main.as_ref())),
            case["message"],
            "{input}"
        );
    }
    Ok(())
}

#[test]
fn main_fix_routing() -> Res<()> {
    for case in list(&cases()?["route"])? {
        let input = &case["input"];
        let candidates: Vec<MainCandidate> = de(&input["candidates"])?;
        let got = route_main_fix(&candidates, text(&input["previous"]));
        assert_eq!(json!(got), case["ws"], "{input}");
    }
    Ok(())
}

#[test]
fn duplicate_holders() -> Res<()> {
    for case in list(&cases()?["duplicates"])? {
        let holders: Vec<Holder> = de(&case["input"])?;
        assert_eq!(
            ser(&duplicates_of(&holders))?,
            norm(case["duplicates"].clone())
        );
    }
    Ok(())
}

fn bots(doc: &Value) -> Res<Vec<Regex>> {
    list(doc)?
        .iter()
        .map(|bot| {
            let source = text(&bot["source"]).ok_or("a bot source")?;
            let flags = text(&bot["flags"]).ok_or("a bot flags")?;
            Ok(Regex::with_flags(source, flags)?)
        })
        .collect()
}

#[test]
fn triggers_and_what_firing_them_records() -> Res<()> {
    for case in list(&cases()?["triggers"])? {
        let input = &case["input"];
        let entry: WatchEntry = de(&input["entry"])?;
        let got = triggers_for(
            &entry,
            &de(&input["row"])?,
            &bots(&input["bots"])?,
            &de::<TriggerGate>(&input["gate"])?,
        );
        assert_eq!(ser(&got)?, norm(case["triggers"].clone()), "{input}");
        let row = de(&input["row"])?;
        let fired = mark_sent(&entry, &got, "2026-12-15T00:00:00.000Z", &row);
        assert_eq!(ser(&fired)?, norm(case["fired"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn rearming() -> Res<()> {
    for case in list(&cases()?["rearm"])? {
        let input = &case["input"];
        let fired: WatchFired = de(&input["fired"])?;
        let got = rearm_fired(
            Some(&fired),
            text(&input["ci"]),
            input["botThreads"].as_u64(),
            text(&input["mergeable"]),
        );
        assert_eq!(json!(got.is_some()), case["changed"], "{input}");
        assert_eq!(
            ser(&got.unwrap_or(fired))?,
            norm(case["fired"].clone()),
            "{input}"
        );
    }
    Ok(())
}

#[test]
fn manual_wakes() -> Res<()> {
    for case in list(&cases()?["manual"])? {
        let row: PrFacts = de(&case["input"])?;
        assert_eq!(
            ser(&manual_triggers(&row))?,
            norm(case["triggers"].clone()),
            "{}",
            case["input"]
        );
    }
    Ok(())
}

#[test]
fn prompts() -> Res<()> {
    for case in list(&cases()?["prompt"])? {
        let input = &case["input"];
        let triggers: Vec<Trigger> = de(&input["triggers"])?;
        let layer: Option<TaskLayer> = de(&input["layer"])?;
        let got = prompt_for(
            &triggers,
            text(&input["url"]).expect("url"),
            text(&input["digest"]),
            layer.as_ref(),
        );
        assert_eq!(json!(got), case["prompt"], "{input}");
    }
    Ok(())
}

#[test]
fn block_verdicts() -> Res<()> {
    for case in list(&cases()?["verdict"])? {
        let input = &case["input"];
        let blocker: PrBlocker = de(&input["onPr"])?;
        let seen: Option<BlockSeen> = de(&input["seen"])?;
        let item: Option<ForgeItem> = input["read"].get("item").map(de).transpose()?;
        let read = match text(&input["read"]["kind"]).expect("kind") {
            "unread" => BlockRead::Unread,
            "missing" => BlockRead::Missing,
            _ => BlockRead::Item(item.as_ref().expect("an item")),
        };
        let got = pr_block_verdict(&blocker, seen.as_ref(), read);
        assert_eq!(ser(&got)?, norm(case["decision"].clone()), "{input}");
    }
    Ok(())
}

#[test]
fn block_references() -> Res<()> {
    for case in list(&cases()?["parseBlocker"])? {
        let got = parse_pr_blocker(text(&case["ref"]).expect("ref"));
        assert_eq!(ser(&got)?, norm(case["blocker"].clone()), "{}", case["ref"]);
    }
    Ok(())
}

#[test]
fn main_red_queries() -> Res<()> {
    for case in list(&cases()?["mainRed"]["query"])? {
        let slugs: Vec<String> = de(&case["slugs"])?;
        assert_eq!(json!(main_red_query(&slugs)), case["query"], "{slugs:?}");
    }
    Ok(())
}

#[test]
fn main_red_replies() -> Res<()> {
    for case in list(&cases()?["mainRed"]["parse"])? {
        let slugs: Vec<String> = de(&case["slugs"])?;
        let out = text(&case["out"]).expect("out");
        match parse_main_red(BOTS, out, &slugs) {
            Ok(red) => {
                assert_eq!(
                    ser::<BTreeMap<_, _>>(&red)?,
                    norm(case["red"].clone()),
                    "{out}"
                );
            }
            Err(err) => assert_eq!(json!(err.to_string()), case["error"], "{out}"),
        }
    }
    Ok(())
}

#[test]
fn throttle() -> Res<()> {
    for case in list(&cases()?["due"])? {
        let input = &case["input"];
        let got = is_due(
            input["at"].as_u64(),
            input["now"].as_u64().expect("now"),
            input["intervalMs"].as_u64().expect("interval"),
        );
        assert_eq!(json!(got), case["due"], "{input}");
    }
    Ok(())
}
