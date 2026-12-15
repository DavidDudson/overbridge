//! Parity with the TypeScript reclaimer: `proto/fixtures/reclaim/cases.json` is recorded from `src/reclaim.ts` and `src/pressure.ts` by
//! `tools/record-reclaim-fixtures.ts` (`test/reclaim-fixtures.test.ts` fails when it drifts), so every expected value here is one the TS
//! planners produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use ob_proc::usage::UsageGroup;
use obd::pressure::{
    Candidates, MachineConfig, PressureAction, PressureInput, PressureNote, Why, assess,
    deprioritise_targets, describe_action, machine_line, plan_pressure, pressure_message,
    rank_victims, victims_of,
};
use obd::pressure_state::{Paused, PressureState, Sleeper};
use obd::reclaim::{
    Machine, ReclaimConfig, ReclaimInput, ReclaimState, clip, heavy_roots, plan_reclaim,
    program_of, reclaim_message,
};
use obd::usage_record::MachineSample;
use pretty_assertions::assert_eq;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

fn cases() -> Value {
    let v: Value = serde_json::from_str(include_str!("../../../proto/fixtures/reclaim/cases.json"))
        .expect("cases.json parses");
    for key in [
        "program", "heavy", "reclaim", "assess", "victims", "pressure",
    ] {
        assert!(
            !v[key].as_array().expect("list").is_empty(),
            "{key} has no cases"
        );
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

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn num(v: &Value) -> f64 {
    v.as_f64().expect("a number")
}

fn machine(v: &Value) -> Machine {
    Machine {
        cores: u32::try_from(v["cores"].as_u64().expect("cores")).expect("fits"),
        mem_kb: num(&v["memKb"]),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("a list")
        .iter()
        .map(|s| text(s).to_owned())
        .collect()
}

fn assessment(a: &obd::pressure::Assessment) -> Value {
    json!({"cpuHot": a.cpu_hot, "memHot": a.mem_hot, "critical": a.critical, "calm": a.calm, "reasons": a.reasons})
}

fn action_of(v: &Value) -> PressureAction {
    let why = |v: &Value| {
        if text(&v["why"]) == "calm" {
            Why::Calm
        } else {
            Why::Expired
        }
    };
    match text(&v["type"]) {
        "deprioritise" => PressureAction::Deprioritise {
            victim: de(&v["victim"]),
        },
        "pause" => PressureAction::Pause {
            victim: de(&v["victim"]),
        },
        "sleep" => PressureAction::Sleep {
            victim: de(&v["victim"]),
        },
        "kill" => PressureAction::Kill {
            victim: de(&v["victim"]),
            was_asleep: v["wasAsleep"].as_bool().expect("bool"),
        },
        "resume" => PressureAction::Resume {
            sleeper: de::<Sleeper>(&v["sleeper"]),
            why: why(v),
        },
        "unpause" => PressureAction::Unpause {
            paused: de::<Paused>(&v["paused"]),
            why: why(v),
        },
        "remove" => PressureAction::Remove {
            paused: de::<Paused>(&v["paused"]),
        },
        other => panic!("unknown action {other}"),
    }
}

fn action_json(a: &PressureAction) -> Value {
    let why = |w: Why| w.name();
    let mut v = match a {
        PressureAction::Deprioritise { victim }
        | PressureAction::Pause { victim }
        | PressureAction::Sleep { victim } => json!({"victim": ser(victim)}),
        PressureAction::Kill { victim, was_asleep } => {
            json!({"victim": ser(victim), "wasAsleep": was_asleep})
        }
        PressureAction::Resume { sleeper, why: w } => {
            json!({"sleeper": ser(sleeper), "why": why(*w)})
        }
        PressureAction::Unpause { paused, why: w } => {
            json!({"paused": ser(paused), "why": why(*w)})
        }
        PressureAction::Remove { paused } => json!({"paused": ser(paused)}),
    };
    v["type"] = json!(a.name());
    norm(v)
}

fn class_rank(classes: &Value) -> impl Fn(&str) -> usize + '_ {
    move |ws| {
        let r = classes["ranks"]
            .get(ws)
            .unwrap_or_else(|| &classes["fallback"]);
        usize::try_from(r.as_u64().expect("rank")).expect("fits")
    }
}

fn count(classes: &Value) -> usize {
    usize::try_from(classes["count"].as_u64().expect("count")).expect("fits")
}

#[test]
fn programs_match_ts() {
    for c in cases()["program"].as_array().expect("list") {
        let got = program_of(text(&c["label"]));
        assert_eq!(got.as_deref(), c["program"].as_str(), "{c}");
    }
}

#[test]
fn heavy_roots_match_ts() {
    for c in cases()["heavy"].as_array().expect("list") {
        let group: UsageGroup = de(&c["group"]);
        assert_eq!(
            ser(&heavy_roots(&group)),
            norm(c["roots"].clone()),
            "{}",
            group.name
        );
    }
}

#[test]
fn reclaim_streaks_and_hogs_match_ts() {
    for c in cases()["reclaim"].as_array().expect("list") {
        let i = &c["input"];
        let groups: Vec<UsageGroup> = de(&i["groups"]);
        let config: ReclaimConfig = de(&i["config"]);
        let state: ReclaimState = de(&i["state"]);
        let plan = plan_reclaim(&ReclaimInput {
            groups: &groups,
            machine: machine(&i["machine"]),
            cpu_measured: i["cpuMeasured"].as_bool().expect("bool"),
            config: &config,
            state: &state,
            now: num(&i["now"]),
        });
        let got = json!({"state": ser(&plan.state), "hogs": ser(&plan.hogs)});
        assert_eq!(got, norm(c["plan"].clone()), "{}", c["name"]);
    }
}

#[test]
fn machine_readings_match_ts() {
    for c in cases()["assess"].as_array().expect("list") {
        let config: MachineConfig = de(&c["config"]);
        let sample: MachineSample = de(&c["sample"]);
        assert_eq!(
            assessment(&assess(&sample, &config)),
            norm(c["assessment"].clone()),
            "{c}"
        );
        assert_eq!(machine_line(&sample), text(&c["line"]), "{c}");
    }
}

#[test]
fn victims_and_their_order_match_ts() {
    for c in cases()["victims"].as_array().expect("list") {
        let config: MachineConfig = de(&c["config"]);
        let groups: Vec<UsageGroup> = de(&c["groups"]);
        let m = machine(&json!({"cores": 4, "memKb": 16_000_000}));
        let rank = class_rank(&c["classes"]);
        let cand = Candidates {
            groups: &groups,
            machine: m,
            class_rank: &rank,
            class_count: count(&c["classes"]),
            config: &config,
        };
        let mut all = Vec::new();
        for (g, want) in groups.iter().zip(c["perGroup"].as_array().expect("list")) {
            let v = victims_of(g, m, config.min_share);
            assert_eq!(ser(&v), norm(want["victims"].clone()), "{}", g.name);
            all.extend(v);
        }
        assert_eq!(
            ser(&rank_victims(&all, &cand, false)),
            norm(c["ranked"]["cpu"].clone())
        );
        assert_eq!(
            ser(&rank_victims(&all, &cand, true)),
            norm(c["ranked"]["memory"].clone())
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &[], false)),
            norm(c["deprioritise"]["none"].clone())
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &["mid".to_owned()], false)),
            norm(c["deprioritise"]["after"].clone())
        );
    }
}

#[test]
fn every_rung_of_the_ladder_matches_ts() {
    for c in cases()["pressure"].as_array().expect("list") {
        let i = &c["input"];
        let groups: Vec<UsageGroup> = de(&i["groups"]);
        let config: MachineConfig = de(&i["config"]);
        let sample: MachineSample = de(&i["sample"]);
        let state: PressureState = de(&i["state"]);
        let rank = class_rank(&i["classes"]);
        let listed = |v: &Value| (!v.is_null()).then(|| strings(v));
        let (pausable, idle) = (listed(&i["pausable"]), listed(&i["idle"]));
        let can = |ws: &str| pausable.as_ref().is_some_and(|l| l.iter().any(|w| w == ws));
        let is_idle = |ws: &str| idle.as_ref().is_some_and(|l| l.iter().any(|w| w == ws));
        let plan = plan_pressure(&PressureInput {
            candidates: Candidates {
                groups: &groups,
                machine: machine(&i["machine"]),
                class_rank: &rank,
                class_count: count(&i["classes"]),
                config: &config,
            },
            pausable: pausable.is_some().then_some(&can),
            idle: idle.is_some().then_some(&is_idle),
            sample: &sample,
            state: &state,
            now: num(&i["now"]),
        });
        let got = json!({
            "state": ser(&plan.state),
            "actions": plan.actions.iter().map(action_json).collect::<Vec<_>>(),
            "assessment": assessment(&plan.assessment),
        });
        assert_eq!(got, norm(c["plan"].clone()), "{}", c["name"]);
    }
}

#[test]
fn messages_the_agent_reads_match_ts_to_the_byte() {
    let m = &cases()["messages"];
    let note = PressureNote {
        machine: text(&m["note"]["machine"]).to_owned(),
        reasons: strings(&m["note"]["reasons"]),
        sleep_max_seconds: m["note"]["sleepMaxSeconds"].as_u64().expect("secs"),
    };
    for c in m["actions"].as_array().expect("list") {
        let action = action_of(&c["action"]);
        assert_eq!(describe_action(&action), text(&c["line"]), "{c}");
        let want = c["message"].as_str();
        let got = action
            .victim()
            .and_then(|_| pressure_message(&action, &note));
        assert_eq!(got.as_deref(), want, "{}", c["line"]);
    }
    for c in m["reclaim"].as_array().expect("list") {
        let hog = obd::reclaim::Hog {
            ws: text(&c["hog"]["ws"]).to_owned(),
            reason: de(&c["hog"]["reason"]),
            cpu_percent: num(&c["hog"]["cpuPercent"]),
            mem_percent: num(&c["hog"]["memPercent"]),
            roots: Vec::new(),
        };
        let roots: Vec<obd::reclaim::HeavyRoot> = c["hog"]["roots"]
            .as_array()
            .expect("list")
            .iter()
            .map(|r| obd::reclaim::HeavyRoot {
                pid: de(&r["pid"]),
                label: text(&r["label"]).to_owned(),
                procs: de(&r["procs"]),
                pids: de(&r["pids"]),
            })
            .collect();
        let hog = obd::reclaim::Hog { roots, ..hog };
        assert_eq!(
            reclaim_message(&hog, 3, 20),
            text(&c["message"]),
            "{}",
            hog.ws
        );
    }
    assert_eq!(clip("héllo 😀 world", 8), "héllo 😀");
}
