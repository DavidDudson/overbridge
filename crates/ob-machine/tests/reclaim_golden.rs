//! Golden cases in `proto/fixtures/reclaim/cases.json` (the source of truth, edited by hand when
//! the rule changes).
use ob_machine::pressure::{
    self, Candidates, MachineConfig, Why, assess, deprioritise_targets, describe_action,
    machine_line, rank_victims, victims_of,
};
use ob_machine::pressure_state::{Paused, PressureState, Sleeper};
use ob_machine::reclaim::{self, Machine, clip, heavy_roots, is_heavy_proc, program_of};
use ob_machine::usage_record::MachineSample;
use ob_proc::usage;
use std::collections::HashMap;

use pretty_assertions::assert_eq;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

const PROVIDERS: ob_provider::Registry = ob_provider::Registry::new(&[
    ob_provider_rust::PROVIDER,
    ob_provider_nx::PROVIDER,
    ob_provider_typescript::PROVIDER,
]);

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn cases() -> Res<Value> {
    let value: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reclaim/cases.json"))?;
    for key in [
        "program", "heavy", "reclaim", "assess", "victims", "pressure",
    ] {
        assert!(
            !value
                .get(key)
                .and_then(Value::as_array)
                .ok_or("list")?
                .is_empty(),
            "{key} has no cases"
        );
    }
    Ok(value)
}

/// As JS prints it: whole numbers are one kind, and an absent field is a missing one.
fn norm(value: Value) -> Res<Value> {
    Ok(match value {
        Value::Number(count) => json!(count.as_f64().ok_or("a finite number")?),
        Value::Array(left) => Value::Array(left.into_iter().map(norm).collect::<Res<Vec<_>>>()?),
        Value::Object(item) => Value::Object(
            item.into_iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| -> Res<(String, Value)> { Ok((key, norm(value)?)) })
                .collect::<Res<Map<_, _>>>()?,
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    })
}

fn ser<Item: Serialize>(value: &Item) -> Res<Value> {
    norm(serde_json::to_value(value)?)
}

fn de<Item: DeserializeOwned>(value: &Value) -> Res<Item> {
    Ok(serde_json::from_value(value.clone()).map_err(|err| format!("{err}: {value}"))?)
}

fn text(value: &Value) -> Res<&str> {
    Ok(value.as_str().ok_or("a string")?)
}

fn num(value: &Value) -> Res<f64> {
    Ok(value.as_f64().ok_or("a number")?)
}

fn machine(value: &Value) -> Res<Machine> {
    Ok(Machine {
        cores: u32::try_from(value["cores"].as_u64().ok_or("cores")?)?,
        mem_kb: num(&value["memKb"])?,
    })
}

fn strings(value: &Value) -> Res<Vec<String>> {
    value
        .as_array()
        .ok_or("a list")?
        .iter()
        .map(|stream| Ok(text(stream)?.to_owned()))
        .collect()
}

fn assessment(left: &pressure::Assessment) -> Value {
    json!({"cpuHot": left.cpu_hot, "memHot": left.memory.hot, "critical": left.memory.critical, "calm": left.calm, "reasons": left.reasons})
}

fn action_of(value: &Value) -> Res<pressure::Action> {
    let why = |value: &Value| -> Res<Why> {
        Ok(if text(&value["why"])? == "calm" {
            Why::Calm
        } else {
            Why::Expired
        })
    };
    Ok(match text(&value["type"])? {
        "deprioritise" => pressure::Action::Deprioritise {
            victim: de(&value["victim"])?,
        },
        "pause" => pressure::Action::Pause {
            victim: de(&value["victim"])?,
        },
        "sleep" => pressure::Action::Sleep {
            victim: de(&value["victim"])?,
        },
        "kill" => pressure::Action::Kill {
            victim: de(&value["victim"])?,
            was_asleep: value["wasAsleep"].as_bool().ok_or("bool")?,
        },
        "resume" => pressure::Action::Resume {
            sleeper: de::<Sleeper>(&value["sleeper"])?,
            why: why(value)?,
        },
        "unpause" => pressure::Action::Unpause {
            paused: de::<Paused>(&value["paused"])?,
            why: why(value)?,
        },
        "remove" => pressure::Action::Remove {
            paused: de::<Paused>(&value["paused"])?,
        },
        other => return Err(format!("unknown action {other}").into()),
    })
}

fn action_json(left: &pressure::Action) -> Res<Value> {
    let why = |item: Why| item.name();
    let mut value = match left {
        pressure::Action::Deprioritise { victim }
        | pressure::Action::Pause { victim }
        | pressure::Action::Sleep { victim } => json!({"victim": ser(victim)?}),
        pressure::Action::Kill { victim, was_asleep } => {
            json!({"victim": ser(victim)?, "wasAsleep": was_asleep})
        }
        pressure::Action::Resume { sleeper, why: item } => {
            json!({"sleeper": ser(sleeper)?, "why": why(*item)})
        }
        pressure::Action::Unpause { paused, why: item } => {
            json!({"paused": ser(paused)?, "why": why(*item)})
        }
        pressure::Action::Remove { paused } => json!({"paused": ser(paused)?}),
    };
    value
        .as_object_mut()
        .ok_or("an object")?
        .insert("type".to_owned(), json!(left.name()));
    norm(value)
}

fn rank_of(value: &Value) -> Res<usize> {
    Ok(usize::try_from(value.as_u64().ok_or("rank")?)?)
}

fn class_rank(classes: &Value) -> Res<impl Fn(&str) -> usize + use<>> {
    let fallback = rank_of(&classes["fallback"])?;
    let ranks = classes["ranks"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(ws, reply)| -> Res<(String, usize)> { Ok((ws.clone(), rank_of(reply)?)) })
        .collect::<Res<HashMap<_, _>>>()?;
    Ok(move |ws: &str| ranks.get(ws).copied().unwrap_or(fallback))
}

fn count(classes: &Value) -> Res<usize> {
    Ok(usize::try_from(classes["count"].as_u64().ok_or("count")?)?)
}

#[test]
fn programs_match_ts() -> Res<()> {
    for item in cases()?["program"].as_array().ok_or("list")? {
        let got = program_of(text(&item["label"])?);
        assert_eq!(got.as_deref(), item["program"].as_str(), "{item}");
    }
    Ok(())
}

#[test]
fn heavy_roots_match_ts() -> Res<()> {
    for item in cases()?["heavy"].as_array().ok_or("list")? {
        let group: usage::Group = de(&item["group"])?;
        assert_eq!(
            ser(&heavy_roots(PROVIDERS, &group))?,
            norm(item["roots"].clone())?,
            "{}",
            group.name
        );
    }
    Ok(())
}

#[test]
fn reclaim_streaks_and_hogs_match_ts() -> Res<()> {
    for item in cases()?["reclaim"].as_array().ok_or("list")? {
        let index = &item["input"];
        let groups: Vec<usage::Group> = de(&index["groups"])?;
        let config: reclaim::Config = de(&index["config"])?;
        let state: reclaim::State = de(&index["state"])?;
        let plan = reclaim::plan(&reclaim::Input {
            providers: PROVIDERS,
            groups: &groups,
            machine: machine(&index["machine"])?,
            cpu_measured: index["cpuMeasured"].as_bool().ok_or("bool")?,
            config: &config,
            state: &state,
            now: num(&index["now"])?,
        });
        let got = json!({"state": ser(&plan.state)?, "hogs": ser(&plan.hogs)?});
        assert_eq!(got, norm(item["plan"].clone())?, "{}", item["name"]);
    }
    Ok(())
}

#[test]
fn machine_readings_match_ts() -> Res<()> {
    for item in cases()?["assess"].as_array().ok_or("list")? {
        let config: MachineConfig = de(&item["config"])?;
        let sample: MachineSample = de(&item["sample"])?;
        assert_eq!(
            assessment(&assess(&sample, &config)),
            norm(item["assessment"].clone())?,
            "{item}"
        );
        assert_eq!(machine_line(&sample), text(&item["line"])?, "{item}");
    }
    Ok(())
}

#[test]
fn victims_and_their_order_match_ts() -> Res<()> {
    for item in cases()?["victims"].as_array().ok_or("list")? {
        let config: MachineConfig = de(&item["config"])?;
        let groups: Vec<usage::Group> = de(&item["groups"])?;
        let entry = machine(&json!({"cores": 4, "memKb": 16_000_000}))?;
        let rank = class_rank(&item["classes"])?;
        let cand = Candidates {
            providers: PROVIDERS,
            groups: &groups,
            machine: entry,
            class_rank: &rank,
            behind: &|_| 0,
            class_count: count(&item["classes"])?,
            config: &config,
        };
        let mut all = Vec::new();
        for (guard, want) in groups
            .iter()
            .zip(item["perGroup"].as_array().ok_or("list")?)
        {
            let value = victims_of(PROVIDERS, guard, entry, config.min_share);
            assert_eq!(
                ser(&value)?,
                norm(want["victims"].clone())?,
                "{}",
                guard.name
            );
            all.extend(value);
        }
        assert_eq!(
            ser(&rank_victims(&all, &cand, false))?,
            norm(item["ranked"]["cpu"].clone())?,
            "cpu ranking of {}",
            item["name"]
        );
        assert_eq!(
            ser(&rank_victims(&all, &cand, true))?,
            norm(item["ranked"]["memory"].clone())?,
            "memory ranking of {}",
            item["name"]
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &[], false))?,
            norm(item["deprioritise"]["none"].clone())?,
            "deprioritise with none of {}",
            item["name"]
        );
        assert_eq!(
            ser(&deprioritise_targets(&cand, &["mid".to_owned()], false))?,
            norm(item["deprioritise"]["after"].clone())?,
            "deprioritise after mid of {}",
            item["name"]
        );
    }
    Ok(())
}

#[test]
fn every_rung_of_the_ladder_matches_ts() -> Res<()> {
    for item in cases()?["pressure"].as_array().ok_or("list")? {
        let index = &item["input"];
        let groups: Vec<usage::Group> = de(&index["groups"])?;
        let config: MachineConfig = de(&index["config"])?;
        let sample: MachineSample = de(&index["sample"])?;
        let state: PressureState = de(&index["state"])?;
        let rank = class_rank(&index["classes"])?;
        let listed = |value: &Value| -> Res<Option<Vec<String>>> {
            if value.is_null() {
                Ok(None)
            } else {
                Ok(Some(strings(value)?))
            }
        };
        let (pausable, idle) = (listed(&index["pausable"])?, listed(&index["idle"])?);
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
                providers: PROVIDERS,
                groups: &groups,
                machine: machine(&index["machine"])?,
                class_rank: &rank,
                behind: &|_| 0,
                class_count: count(&index["classes"])?,
                config: &config,
            },
            pausable: pausable.is_some().then_some(&can),
            idle: idle.is_some().then_some(&is_idle),
            sample: &sample,
            state: &state,
            now: num(&index["now"])?,
        });
        let got = json!({
            "state": ser(&plan.state)?,
            "actions": plan.actions.iter().map(action_json).collect::<Res<Vec<_>>>()?,
            "assessment": assessment(&plan.assessment),
        });
        assert_eq!(got, norm(item["plan"].clone())?, "{}", item["name"]);
    }
    Ok(())
}

#[test]
fn messages_the_agent_reads_match_ts_to_the_byte() -> Res<()> {
    let all = cases()?;
    let item = &all["messages"];
    let note = pressure::Note {
        machine: text(&item["note"]["machine"])?.to_owned(),
        reasons: strings(&item["note"]["reasons"])?,
        sleep_max_seconds: item["note"]["sleepMaxSeconds"].as_u64().ok_or("secs")?,
    };
    for entry in item["actions"].as_array().ok_or("list")? {
        let action = action_of(&entry["action"])?;
        assert_eq!(describe_action(&action), text(&entry["line"])?, "{entry}");
        let want = entry["message"].as_str();
        let got = action
            .victim()
            .and_then(|_| pressure::message(&action, &note));
        assert_eq!(got.as_deref(), want, "{}", entry["line"]);
    }
    for entry in item["reclaim"].as_array().ok_or("list")? {
        let hog = reclaim::Hog {
            ws: text(&entry["hog"]["ws"])?.to_owned(),
            reason: de(&entry["hog"]["reason"])?,
            cpu_percent: num(&entry["hog"]["cpuPercent"])?,
            mem_percent: num(&entry["hog"]["memPercent"])?,
            roots: Vec::new(),
        };
        let roots = entry["hog"]["roots"]
            .as_array()
            .ok_or("list")?
            .iter()
            .map(|reply| -> Res<reclaim::HeavyRoot> {
                Ok(reclaim::HeavyRoot {
                    pid: de(&reply["pid"])?,
                    label: text(&reply["label"])?.to_owned(),
                    procs: de(&reply["procs"])?,
                    pids: de(&reply["pids"])?,
                })
            })
            .collect::<Res<Vec<_>>>()?;
        let hog = reclaim::Hog { roots, ..hog };
        assert_eq!(
            reclaim::message(&hog, 3, 20),
            text(&entry["message"])?,
            "{}",
            hog.ws
        );
    }
    assert_eq!(
        clip("héllo 😀 world", 8),
        "héllo 😀",
        "clip on a char boundary"
    );
    Ok(())
}

#[test]
fn cargo_trees_are_heavy_and_a_just_recipe_is_not_by_itself() {
    let node = |label: &str| usage::ProcNode {
        pid: 1,
        comm: String::new(),
        label: label.to_owned(),
        cpu_percent: 0.0,
        rss_kb: 0,
        elapsed_seconds: 0.0,
        gpu_percent: None,
        children: Vec::new(),
    };

    assert!(is_heavy_proc(
        PROVIDERS,
        &node("/nix/store/x/bin/cargo build --locked")
    ));
    assert!(!is_heavy_proc(PROVIDERS, &node("just deploy")));
    assert!(!is_heavy_proc(PROVIDERS, &node("bash")));
}
