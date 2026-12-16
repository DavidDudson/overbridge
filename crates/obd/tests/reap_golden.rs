//! Golden cases in `proto/fixtures/reap/cases.json` (the source of truth, edited by hand when the rule changes).
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::{HashMap, HashSet};

use ob_proc::model::ProcInfo;
use obd::pass::PassError;
use obd::reap::{ReapEffects, ReapInput, ReapRead, TmpFile, dead_tmp_files, reap};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn cases() -> Value {
    let value: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reap/cases.json"))
            .expect("cases.json parses");
    for key in ["reap", "tmp"] {
        assert!(!value[key].is_null(), "{key} has no cases");
    }
    value
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|text| text.as_str().expect("a string").to_owned())
        .collect()
}

#[derive(Default)]
struct Fake {
    known: Option<HashSet<String>>,
    folders: HashSet<String>,
    holds: HashSet<String>,
    pending: Vec<String>,
    move_fails: HashMap<String, String>,
    killed: Vec<Vec<u32>>,
    removed: Vec<String>,
    pruned: u32,
    set_pending: Option<Vec<String>>,
}

impl ReapRead for Fake {
    fn known(&self) -> Option<HashSet<String>> {
        self.known.clone()
    }

    fn holds_workspace(&self, ws: &str) -> bool {
        self.holds.contains(ws)
    }

    fn folder_exists(&self, ws: &str) -> bool {
        self.folders.contains(ws)
    }

    fn pending(&self) -> Vec<String> {
        self.pending.clone()
    }
}

impl ReapEffects for Fake {
    fn remove_folder(&mut self, ws: &str) -> Result<(), PassError> {
        if let Some(err) = self.move_fails.get(ws) {
            return Err(err.clone().into());
        }
        self.removed.push(ws.to_owned());
        Ok(())
    }

    fn prune(&mut self) {
        self.pruned += 1;
    }

    fn set_pending(&mut self, ws: &[String]) {
        self.set_pending = Some(ws.to_vec());
    }

    fn kill(&mut self, pids: &[u32]) {
        self.killed.push(pids.to_vec());
    }
}

#[test]
fn passes_match_ts() {
    for item in cases()["reap"].as_array().expect("list") {
        let index = &item["input"];
        let procs: Vec<ProcInfo> = serde_json::from_value(index["procs"].clone()).expect("procs");
        let mut fake = Fake {
            known: index["known"]
                .as_array()
                .map(|_| strings(&index["known"]).into_iter().collect()),
            folders: strings(&index["folders"]).into_iter().collect(),
            holds: strings(&index["holds"]).into_iter().collect(),
            pending: strings(&index["pending"]),
            move_fails: index["moveFails"]
                .as_object()
                .expect("map")
                .iter()
                .map(|(key, value)| (key.clone(), value.as_str().expect("text").to_owned()))
                .collect(),
            ..Fake::default()
        };
        let report = reap(
            &ReapInput {
                procs: &procs,
                root: index["root"].as_str().expect("root"),
                self_pid: u32::try_from(index["self"].as_u64().expect("self")).expect("fits"),
                dry_run: index["dryRun"].as_bool().expect("bool"),
            },
            &mut fake,
        );
        let got = json!({
            "report": report,
            "killed": fake.killed,
            "removed": fake.removed,
            "pruned": fake.pruned,
            "pending": fake.set_pending,
        });
        let want = json!({
            "report": item["report"],
            "killed": item["killed"],
            "removed": item["removed"],
            "pruned": item["pruned"],
            "pending": item["pending"],
        });
        assert_eq!(got, want, "{}", item["name"]);
    }
}

#[test]
fn dead_temp_files_match_ts() {
    let time = &cases()["tmp"];
    let files: Vec<TmpFile> = time["files"]
        .as_array()
        .expect("list")
        .iter()
        .map(|file| TmpFile {
            name: file["name"].as_str().expect("name").to_owned(),
            mtime_ms: file["mtimeMs"].as_f64().expect("mtime"),
        })
        .collect();
    let alive: Vec<u32> = time["alive"]
        .as_array()
        .expect("list")
        .iter()
        .map(|item| u32::try_from(item.as_u64().expect("pid")).expect("fits"))
        .collect();
    let got = dead_tmp_files(
        &files,
        &|pid| alive.contains(&pid),
        time["now"].as_f64().expect("now"),
    );
    assert_eq!(got, strings(&time["dead"]));
}
