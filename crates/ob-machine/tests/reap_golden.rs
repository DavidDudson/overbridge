//! Golden cases in `proto/fixtures/reap/cases.json` (the source of truth, edited by hand when the
//! rule changes).
use std::collections::{HashMap, HashSet};

use ob_machine::pass;
use ob_machine::reap::{self, TmpFile, dead_tmp_files, reap};
use ob_proc::model::ProcInfo;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn cases() -> Res<Value> {
    let value: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/reap/cases.json"))?;
    for key in ["reap", "tmp"] {
        assert!(
            value.get(key).is_some_and(|cases| !cases.is_null()),
            "{key} has no cases"
        );
    }
    Ok(value)
}

fn strings(value: &Value) -> Res<Vec<String>> {
    value
        .as_array()
        .ok_or("a list")?
        .iter()
        .map(|text| -> Res<String> { Ok(text.as_str().ok_or("a string")?.to_owned()) })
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

impl reap::Read for Fake {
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

impl reap::Effects for Fake {
    fn remove_folder(&mut self, ws: &str) -> Result<(), pass::Failure> {
        if let Some(err) = self.move_fails.get(ws) {
            return Err(err.clone().into());
        }
        self.removed.push(ws.to_owned());
        Ok(())
    }

    fn prune(&mut self) {
        self.pruned = self.pruned.saturating_add(1);
    }

    fn set_pending(&mut self, ws: &[String]) {
        self.set_pending = Some(ws.to_vec());
    }

    fn kill(&mut self, pids: &[u32]) {
        self.killed.push(pids.to_vec());
    }
}

#[test]
fn passes_match_ts() -> Res<()> {
    for item in cases()?["reap"].as_array().ok_or("list")? {
        let index = &item["input"];
        let procs: Vec<ProcInfo> = serde_json::from_value(index["procs"].clone())?;
        let mut fake = Fake {
            known: index["known"]
                .as_array()
                .map(|_| -> Res<HashSet<String>> {
                    Ok(strings(&index["known"])?.into_iter().collect())
                })
                .transpose()?,
            folders: strings(&index["folders"])?.into_iter().collect(),
            holds: strings(&index["holds"])?.into_iter().collect(),
            pending: strings(&index["pending"])?,
            move_fails: index["moveFails"]
                .as_object()
                .ok_or("map")?
                .iter()
                .map(|(key, value)| -> Res<(String, String)> {
                    Ok((key.clone(), value.as_str().ok_or("text")?.to_owned()))
                })
                .collect::<Res<HashMap<_, _>>>()?,
            ..Fake::default()
        };
        let report = reap(
            &reap::Input {
                procs: &procs,
                root: index["root"].as_str().ok_or("root")?,
                self_pid: u32::try_from(index["self"].as_u64().ok_or("self")?)?,
                dry_run: index["dryRun"].as_bool().ok_or("bool")?,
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
    Ok(())
}

#[test]
fn dead_temp_files_match_ts() -> Res<()> {
    let all = cases()?;
    let time = &all["tmp"];
    let files = time["files"]
        .as_array()
        .ok_or("list")?
        .iter()
        .map(|file| -> Res<TmpFile> {
            Ok(TmpFile {
                name: file["name"].as_str().ok_or("name")?.to_owned(),
                mtime_ms: file["mtimeMs"].as_f64().ok_or("mtime")?,
            })
        })
        .collect::<Res<Vec<_>>>()?;
    let alive = time["alive"]
        .as_array()
        .ok_or("list")?
        .iter()
        .map(|item| -> Res<u32> { Ok(u32::try_from(item.as_u64().ok_or("pid")?)?) })
        .collect::<Res<Vec<_>>>()?;
    let got = dead_tmp_files(
        &files,
        &|pid| alive.contains(&pid),
        time["now"].as_f64().ok_or("now")?,
    );
    assert_eq!(got, strings(&time["dead"])?, "dead temp files");
    Ok(())
}
