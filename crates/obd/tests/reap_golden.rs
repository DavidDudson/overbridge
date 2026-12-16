//! Parity with the TypeScript reap pass: `proto/fixtures/reap/cases.json` is recorded from `src/reap.ts` by
//! `tools/record-reap-fixtures.ts` (`test/reap-fixtures.test.ts` fails when it drifts), so every expected value here is one
//! the TS pass produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::{HashMap, HashSet};

use ob_proc::model::ProcInfo;
use obd::reap::{ReapEffects, ReapInput, ReapRead, TmpFile, dead_tmp_files, reap};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn cases() -> Value {
    let v: Value = serde_json::from_str(include_str!("../../../proto/fixtures/reap/cases.json"))
        .expect("cases.json parses");
    for key in ["reap", "tmp"] {
        assert!(!v[key].is_null(), "{key} has no cases");
    }
    v
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("a list")
        .iter()
        .map(|s| s.as_str().expect("a string").to_owned())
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
    fn remove_folder(&mut self, ws: &str) -> Result<(), String> {
        if let Some(e) = self.move_fails.get(ws) {
            return Err(e.clone());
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
    for c in cases()["reap"].as_array().expect("list") {
        let i = &c["input"];
        let procs: Vec<ProcInfo> = serde_json::from_value(i["procs"].clone()).expect("procs");
        let mut fake = Fake {
            known: i["known"]
                .as_array()
                .map(|_| strings(&i["known"]).into_iter().collect()),
            folders: strings(&i["folders"]).into_iter().collect(),
            holds: strings(&i["holds"]).into_iter().collect(),
            pending: strings(&i["pending"]),
            move_fails: i["moveFails"]
                .as_object()
                .expect("map")
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().expect("text").to_owned()))
                .collect(),
            ..Fake::default()
        };
        let report = reap(
            &ReapInput {
                procs: &procs,
                root: i["root"].as_str().expect("root"),
                self_pid: u32::try_from(i["self"].as_u64().expect("self")).expect("fits"),
                dry_run: i["dryRun"].as_bool().expect("bool"),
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
            "report": c["report"],
            "killed": c["killed"],
            "removed": c["removed"],
            "pruned": c["pruned"],
            "pending": c["pending"],
        });
        assert_eq!(got, want, "{}", c["name"]);
    }
}

#[test]
fn dead_temp_files_match_ts() {
    let t = &cases()["tmp"];
    let files: Vec<TmpFile> = t["files"]
        .as_array()
        .expect("list")
        .iter()
        .map(|f| TmpFile {
            name: f["name"].as_str().expect("name").to_owned(),
            mtime_ms: f["mtimeMs"].as_f64().expect("mtime"),
        })
        .collect();
    let alive: Vec<u32> = t["alive"]
        .as_array()
        .expect("list")
        .iter()
        .map(|p| u32::try_from(p.as_u64().expect("pid")).expect("fits"))
        .collect();
    let got = dead_tmp_files(
        &files,
        &|pid| alive.contains(&pid),
        t["now"].as_f64().expect("now"),
    );
    assert_eq!(got, strings(&t["dead"]));
}
