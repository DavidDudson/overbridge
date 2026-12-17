//! Golden cases in `proto/fixtures/reclaim/cases.json` (the source of truth, edited by hand when the rule changes).
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use ob_proc::usage;
use obd::pressure::{
    self, Candidates, MachineConfig, Why, assess, deprioritise_targets, describe_action,
    machine_line, rank_victims, victims_of,
};
use obd::pressure_state::{Paused, PressureState, Sleeper};
use obd::reclaim::{self, Machine, clip, heavy_roots, program_of};
use obd::usage_record::MachineSample;
use pretty_assertions::assert_eq;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

fn cases() -> Value {
    let value: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reclaim/cases.json"))
            .expect("cases.json parses");
    for key in [
        "program", "heavy", "reclaim", "assess", "victims", "pressure",
    ] {
        assert!(
            !value[key].as_array().expect("list").is_empty(),
            "{key} has no cases"
        );
    }
    value
}

/// JSON as JS would print it: whole numbers are one kind, and an absent field is a missing one.
fn norm(value: Value) -> Value {
    match value {
        Value::Number(count) => json!(count.as_f64().expect("a finite number")),
        Value::Array(left) => Value::Array(left.into_iter().map(norm).collect()),
        Value::Object(item) => Value::Object(
            item.into_iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key, norm(value)))
                .collect::<Map<_, _>>(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    }
}

fn ser<Item: Serialize>(value: &Item) -> Value {
    norm(serde_json::to_value(value).expect("serialises"))
}

fn de<Item: DeserializeOwned>(value: &Value) -> Item {
    serde_json::from_value(value.clone()).unwrap_or_else(|err| panic!("{err}: {value}"))
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn num(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

fn machine(value: &Value) -> Machine {
    Machine {
        cores: u32::try_from(value["cores"].as_u64().expect("cores")).expect("fits"),
        mem_kb: num(&value["memKb"]),
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|stream| text(stream).to_owned())
        .collect()
}

fn assessment(left: &pressure::Assessment) -> Value {
    json!({"cpuHot": left.cpu_hot, "memHot": left.mem_hot, "critical": left.critical, "calm": left.calm, "reasons": left.reasons})
}

fn action_of(value: &Value) -> pressure::Action {
    let why = |value: &Value| {
        if text(&value["why"]) == "calm" {
            Why::Calm
        } else {
            Why::Expired
        }
    };
    match text(&value["type"]) {
        "deprioritise" => pressure::Action::Deprioritise {
            victim: de(&value["victim"]),
        },
        "pause" => pressure::Action::Pause {
            victim: de(&value["victim"]),
        },
        "sleep" => pressure::Action::Sleep {
            victim: de(&value["victim"]),
        },
        "kill" => pressure::Action::Kill {
            victim: de(&value["victim"]),
            was_asleep: value["wasAsleep"].as_bool().expect("bool"),
        },
        "resume" => pressure::Action::Resume {
            sleeper: de::<Sleeper>(&value["sleeper"]),
            why: why(value),
        },
        "unpause" => pressure::Action::Unpause {
            paused: de::<Paused>(&value["paused"]),
            why: why(value),
        },
        "remove" => pressure::Action::Remove {
            paused: de::<Paused>(&value["paused"]),
        },
        other => panic!("unknown action {other}"),
    }
}

fn action_json(left: &pressure::Action) -> Value {
    let why = |item: Why| item.name();
    let mut value = match left {
        pressure::Action::Deprioritise { victim }
        | pressure::Action::Pause { victim }
        | pressure::Action::Sleep { victim } => json!({"victim": ser(victim)}),
        pressure::Action::Kill { victim, was_asleep } => {
            json!({"victim": ser(victim), "wasAsleep": was_asleep})
        }
        pressure::Action::Resume { sleeper, why: item } => {
            json!({"sleeper": ser(sleeper), "why": why(*item)})
        }
        pressure::Action::Unpause { paused, why: item } => {
            json!({"paused": ser(paused), "why": why(*item)})
        }
        pressure::Action::Remove { paused } => json!({"paused": ser(paused)}),
    };
    value["type"] = json!(left.name());
    norm(value)
}

fn class_rank(classes: &Value) -> impl Fn(&str) -> usize + '_ {
    move |ws| {
        let reply = classes["ranks"]
            .get(ws)
            .unwrap_or_else(|| &classes["fallback"]);
        usize::try_from(reply.as_u64().expect("rank")).expect("fits")
    }
}

fn count(classes: &Value) -> usize {
    usize::try_from(classes["count"].as_u64().expect("count")).expect("fits")
}

#[test]
fn programs_match_ts() {
    for item in cases()["program"].as_array().expect("list") {
        let got = program_of(text(&item["label"]));
        assert_eq!(got.as_deref(), item["program"].as_str(), "{item}");
    }
}

#[test]
fn heavy_roots_match_ts() {
    for item in cases()["heavy"].as_array().expect("list") {
        let group: usage::Group = de(&item["group"]);
        assert_eq!(
            ser(&heavy_roots(&group)),
            norm(item["roots"].clone()),
            "{}",
            group.name
        );
    }
}

#[test]
fn reclaim_streaks_and_hogs_match_ts() {
    for item in cases()["reclaim"].as_array().expect("list") {
        let index = &item["input"];
        let groups: Vec<usage::Group> = de(&index["groups"]);
        let config: reclaim::Config = de(&index["config"]);
        let state: reclaim::State = de(&index["state"]);
        let plan = reclaim::plan(&reclaim::Input {
            groups: &groups,
            machine: machine(&index["machine"]),
            cpu_measured: index["cpuMeasured"].as_bool().expect("bool"),
            config: &config,
            state: &state,
            now: num(&index["now"]),
        });
        let got = json!({"state": ser(&plan.state), "hogs": ser(&plan.hogs)});
        assert_eq!(got, norm(item["plan"].clone()), "{}", item["name"]);
    }
}

#[test]
fn machine_readings_match_ts() {
    for item in cases()["assess"].as_array().expect("list") {
        let config: MachineConfig = de(&item["config"]);
        let sample: MachineSample = de(&item["sample"]);
        assert_eq!(
            assessment(&assess(&sample, &config)),
            norm(item["assessment"].clone()),
            "{item}"
        );
        assert_eq!(machine_line(&sample), text(&item["line"]), "{item}");
    }
}

#[test]
fn victims_and_their_order_match_ts() {
    for item in cases()["victims"].as_array().expect("list") {
        let config: MachineConfig = de(&item["config"]);
        let groups: Vec<usage::Group> = de(&item["groups"]);
        let entry = machine(&json!({"cores": 4, "memKb": 16_000_000}));
        let rank = class_rank(&item["classes"]);
        let cand = Candidates {
            groups: &groups,
            machine: entry,
            class_rank: &rank,
            class_count: count(&item["classes"]),
            config: &config,
        };
        let mut all = Vec::new();
        for (guard, want) in groups
            .iter()
            .zip(item["perGroup"].as_array().expect("list"))
        {
            let value = victims_of(guard, entry, config.min_share);
            assert_eq!(ser(&value), norm(want["victims"].clone()), "{}", guard.name);
            all.extend(value);
        }
        assert_eq!(
            ser(&rank_victims(&all, &cand, false)),
            norm(item["ranked"]["cpu"].clone())
        );
        assert_eq!(
            ser(&rank_victims(&all, &cand, true)),
            norm(item["ranked"]["memory"].clone())
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &[], false)),
            norm(item["deprioritise"]["none"].clone())
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &["mid".to_owned()], false)),
            norm(item["deprioritise"]["after"].clone())
        );
    }
}

#[test]
fn every_rung_of_the_ladder_matches_ts() {
    for item in cases()["pressure"].as_array().expect("list") {
        let index = &item["input"];
        let groups: Vec<usage::Group> = de(&index["groups"]);
        let config: MachineConfig = de(&index["config"]);
        let sample: MachineSample = de(&index["sample"]);
        let state: PressureState = de(&index["state"]);
        let rank = class_rank(&index["classes"]);
        let listed = |value: &Value| (!value.is_null()).then(|| strings(value));
        let (pausable, idle) = (listed(&index["pausable"]), listed(&index["idle"]));
        let can = |ws: &str| {
            pausable
                .as_ref()
                .is_some_and(|line| line.iter().any(|entry| entry == ws))
        };
        let is_idle = |ws: &str| {
            idle.as_ref()
                .is_some_and(|line| line.iter().any(|entry| entry == ws))
        };
        let plan = pressure::plan(&pressure::Input {
            candidates: Candidates {
                groups: &groups,
                machine: machine(&index["machine"]),
                class_rank: &rank,
                class_count: count(&index["classes"]),
                config: &config,
            },
            pausable: pausable.is_some().then_some(&can),
            idle: idle.is_some().then_some(&is_idle),
            sample: &sample,
            state: &state,
            now: num(&index["now"]),
        });
        let got = json!({
            "state": ser(&plan.state),
            "actions": plan.actions.iter().map(action_json).collect::<Vec<_>>(),
            "assessment": assessment(&plan.assessment),
        });
        assert_eq!(got, norm(item["plan"].clone()), "{}", item["name"]);
    }
}

#[test]
fn messages_the_agent_reads_match_ts_to_the_byte() {
    let item = &cases()["messages"];
    let note = pressure::Note {
        machine: text(&item["note"]["machine"]).to_owned(),
        reasons: strings(&item["note"]["reasons"]),
        sleep_max_seconds: item["note"]["sleepMaxSeconds"].as_u64().expect("secs"),
    };
    for entry in item["actions"].as_array().expect("list") {
        let action = action_of(&entry["action"]);
        assert_eq!(describe_action(&action), text(&entry["line"]), "{entry}");
        let want = entry["message"].as_str();
        let got = action
            .victim()
            .and_then(|_| pressure::message(&action, &note));
        assert_eq!(got.as_deref(), want, "{}", entry["line"]);
    }
    for entry in item["reclaim"].as_array().expect("list") {
        let hog = reclaim::Hog {
            ws: text(&entry["hog"]["ws"]).to_owned(),
            reason: de(&entry["hog"]["reason"]),
            cpu_percent: num(&entry["hog"]["cpuPercent"]),
            mem_percent: num(&entry["hog"]["memPercent"]),
            roots: Vec::new(),
        };
        let roots: Vec<reclaim::HeavyRoot> = entry["hog"]["roots"]
            .as_array()
            .expect("list")
            .iter()
            .map(|reply| reclaim::HeavyRoot {
                pid: de(&reply["pid"]),
                label: text(&reply["label"]).to_owned(),
                procs: de(&reply["procs"]),
                pids: de(&reply["pids"]),
            })
            .collect();
        let hog = reclaim::Hog { roots, ..hog };
        assert_eq!(
            reclaim::message(&hog, 3, 20),
            text(&entry["message"]),
            "{}",
            hog.ws
        );
    }
    assert_eq!(clip("héllo 😀 world", 8), "héllo 😀");
}
