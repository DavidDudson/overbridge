//! What the sidebar view needs of git and the reaper, which `ob-view` does not read.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use ob_finish::{GitFacts, claims_of, default_base};
use ob_git::CliGit;
use ob_guard::ship_ask::mark_live;
use ob_proto::gui::{HoldMeter, HoldReading};
use ob_state::{Finish, Finisher};
use ob_view::cache_shape::top_cache_fault;
use ob_view::hold::Holds;
use ob_view::read::Tops;
use ob_view::reaper::read_reap_marks;
use ob_view::sidebar::Marks;
use serde::Deserialize as _;
use serde_json::Value;

use ob_machine::pressure::MachineConfig;
use ob_machine::pressure_state::PressureState;
use ob_machine::usage_record::MachineSample;

fn json_at(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// Whether every commit the mark `key` of `record` names is still the head, with no PR.
fn live(root: &Path, ws: &str, record: &Value, key: &str) -> bool {
    let heads = record
        .get(key)
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object);
    let repos = record.get("repos").and_then(Value::as_object);

    heads
        .zip(repos)
        .is_some_and(|(heads, repos)| mark_live(heads, repos, root, ws))
}

/// Whether the agent of `ws` stopped, which is when its work is judged.
fn stopped(meta: &Path, ws: &str) -> bool {
    json_at(&meta.join("agent").join(format!("{ws}.json")))
        .get("state")
        .and_then(Value::as_str)
        == Some("done")
}

/// Where the marks are read from. `machine` is the machine view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub root: &'a Path,
    pub meta: &'a Path,
    pub machine: Option<&'a Value>,
    pub tops: &'a Tops,
}

/// The stopped workspaces and what the machine has to drop, from the machine view.
pub(crate) fn holds(machine: Option<&Value>, limits: Option<&MachineConfig>) -> Holds {
    let Some(pressure) = machine
        .and_then(|view| view.get("pressure"))
        .and_then(|raw| PressureState::deserialize(raw).ok())
    else {
        return Holds::default();
    };

    Holds {
        asleep: pressure
            .asleep
            .iter()
            .map(|sleeper| (sleeper.ws.clone(), whole(sleeper.since)))
            .collect(),
        machine: limits
            .zip(pressure.last.as_ref())
            .map_or_else(Vec::new, |(limits, last)| readings(limits, last)),
        checks: BTreeMap::new(),
        armadas: BTreeMap::new(),
    }
}

/// A float as a whole number; a cast saturates, so a negative or unreadable one is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "percentages and epoch ms"
)]
const fn whole(value: f64) -> u64 {
    value.round() as u64
}

/// The readings still over what calm asks (`pressure.rs`); all of them when none is.
fn readings(limits: &MachineConfig, last: &MachineSample) -> Vec<HoldReading> {
    let of = |meter, pct: f64, under: f64| {
        (
            pct >= under,
            HoldReading {
                meter,
                pct: whole(pct),
                under: whole(under),
            },
        )
    };
    let all = [
        last.cpu_percent
            .map(|cpu| of(HoldMeter::Cpu, cpu, limits.cpu_limit * 0.8)),
        Some(of(
            HoldMeter::Memory,
            last.mem_used_percent,
            limits.memory_percent - 5.0,
        )),
    ];

    all.into_iter()
        .flatten()
        .filter(|(over, _)| *over)
        .map(|(_, reading)| reading)
        .collect()
}

/// The marks of every workspace in `state.json`.
pub(crate) fn marks(
    from: Sources<'_>,
    finisher: &Mutex<Finisher>,
    now_ms: f64,
) -> BTreeMap<String, Marks> {
    let Sources {
        root,
        meta,
        machine,
        tops,
    } = from;
    let state = json_at(&meta.join("state.json"));
    let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let reaped = read_reap_marks(machine, now_ms);
    let done: Vec<String> = workspaces
        .keys()
        .filter(|ws| !reaped.faults.contains_key(*ws) && stopped(meta, ws))
        .cloned()
        .collect();
    let git = GitFacts::new(
        CliGit::default(),
        meta.to_path_buf(),
        root.to_path_buf(),
        Box::new(|ws| claims_of(&state, ws)),
        Box::new(|repo| default_base(root, repo)),
    )
    .holding(Box::new(|ws| {
        tops.get(ws)
            .map(|held| Value::clone(held))
            .filter(|raw| top_cache_fault(raw).is_none())
    }));
    let verdicts = finisher
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .judge(&done, now_ms, |ws| git.facts(ws));

    workspaces
        .iter()
        .map(|(ws, record)| {
            let found = Marks {
                unsaved: reaped.unsaved.contains(ws) || reaped.faults.contains_key(ws),
                stalled: verdicts.get(ws) == Some(&Finish::Stalled),
                cleanup_live: live(root, ws, record, "cleanup"),
                local_review_live: live(root, ws, record, "localReview"),
                checks: false,
            };

            (ws.clone(), found)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn stopped_workspaces_and_the_readings_still_over_calm_are_held() {
        let machine = json!({ "pressure": {
            "asleep": [{ "ws": "a", "since": 5.0 }],
            "last": { "at": 1.0, "cpuPercent": 96.4, "memUsedPercent": 40.0,
                "memAvailKb": 1.0, "memTotalKb": 2.0, "swapUsedPercent": 0.0 }
        } });
        let limits: MachineConfig = serde_json::from_value(json!({
            "enabled": true, "dryRun": false, "cpuLimit": 90.0, "memoryPercent": 92.0,
            "memoryCritical": 97.0, "swapRate": 1.0, "psiMemory": 1.0, "psiCpu": 1.0,
            "samples": 1, "clearSamples": 1, "cooldownSeconds": 1, "sleepMaxSeconds": 1,
            "pause": true, "pauseDieSeconds": 1, "minShare": 1.0, "protect": []
        }))
        .expect("limits");

        let held = holds(Some(&machine), Some(&limits));

        assert_eq!(
            (held.asleep, held.machine),
            (
                BTreeMap::from([("a".to_owned(), 5)]),
                vec![HoldReading {
                    meter: HoldMeter::Cpu,
                    pct: 96,
                    under: 72,
                }]
            )
        );
    }

    #[test]
    fn the_reapers_unsaved_and_faulted_workspaces_are_marked_while_its_reading_is_fresh() {
        let root = tempfile::tempdir().expect("tempdir");
        let state = json!({ "workspaces": { "a": {}, "b": {}, "c": {} } });

        std::fs::write(root.path().join("state.json"), state.to_string()).expect("write");

        let machine =
            json!({ "reap": { "at": 1000, "unsaved": ["a"], "faults": { "b": "unreadable" } } });
        let tops = Tops::default();
        let from = Sources {
            root: root.path(),
            meta: root.path(),
            machine: Some(&machine),
            tops: &tops,
        };
        let unsaved = |now| {
            marks(from, &Mutex::default(), now)
                .into_iter()
                .filter(|(_, found)| found.unsaved)
                .map(|(ws, _)| ws)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            (unsaved(2000.0), unsaved(90_000.0)),
            (vec!["a".to_owned(), "b".to_owned()], Vec::new())
        );
    }
}
