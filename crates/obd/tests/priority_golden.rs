//! Parity with the TypeScript CPU priority pass: `proto/fixtures/priority/cases.json` is recorded from `src/cpu-priority.ts`,
//! `src/cpu-priority-run.ts` and `src/check-priority.ts` by `tools/record-priority-fixtures.ts` (`test/priority-fixtures.test.ts`
//! fails when it drifts), so every expected value here is one the TS pass produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::HashSet;

use ob_proc::model::EnvProc;
use obd::priority::{
    BackgroundPolicy, PriorityClass, PriorityConfig, PriorityEffects, PriorityProcs,
    PriorityReport, apply_priority, class_target, class_targets, protected_pids, workspace_of,
};
use pretty_assertions::assert_eq;
use serde_json::{Map, Value, json};

fn cases() -> Value {
    let v: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/priority/cases.json"))
            .expect("cases.json parses");
    for key in ["classes", "protected", "owners", "apply"] {
        assert!(
            !v[key].as_array().expect("list").is_empty(),
            "{key} has no cases"
        );
    }
    v
}

fn procs(v: &Value) -> Vec<EnvProc> {
    serde_json::from_value(v.clone()).expect("procs")
}

fn pids(v: &Value) -> Vec<u32> {
    v.as_array()
        .expect("list")
        .iter()
        .map(|p| u32::try_from(p.as_u64().expect("pid")).expect("fits"))
        .collect()
}

#[test]
fn class_targets_match_ts() {
    for c in cases()["classes"].as_array().expect("list") {
        let classes = PriorityClass::from_config(&c["classes"]);
        assert_eq!(
            serde_json::to_value(class_targets(&classes)).expect("serialises"),
            c["targets"],
            "{}",
            c["name"]
        );
        for n in c["byName"].as_array().expect("list") {
            let name = n["name"].as_str().expect("name");
            assert_eq!(
                serde_json::to_value(class_target(&classes, name)).expect("serialises"),
                n["target"],
                "{} / {name:?}",
                c["name"]
            );
        }
    }
}

#[test]
fn protected_processes_match_ts() {
    let all = cases();
    let list = procs(&all["procs"]);
    for c in all["protected"].as_array().expect("list") {
        let mut got: Vec<u32> = protected_pids(&list, &pids(&c["extra"]))
            .into_iter()
            .collect();
        got.sort_unstable();
        assert_eq!(got, pids(&c["protected"]), "extra {}", c["extra"]);
    }
}

#[test]
fn workspace_owners_match_ts() {
    let all = cases();
    let list = procs(&all["procs"]);
    for c in all["owners"].as_array().expect("list") {
        let protected: HashSet<u32> = protected_pids(&list, &pids(&c["extra"]));
        let got: Map<String, Value> = workspace_of(&list, &protected)
            .into_iter()
            .map(|(pid, ws)| (pid.to_string(), json!(ws)))
            .collect();
        assert_eq!(Value::Object(got), c["owners"], "extra {}", c["extra"]);
    }
}

struct Fake {
    enabled: bool,
    procs: Option<Vec<EnvProc>>,
    classes: Vec<(String, String)>,
    priority_classes: Vec<PriorityClass>,
    extra: Vec<u32>,
    previous: PriorityReport,
    policy: BackgroundPolicy,
    now: u64,
    commands: Vec<Vec<String>>,
    written: Vec<PriorityReport>,
}

impl PriorityConfig for Fake {
    fn enabled(&self) -> bool {
        self.enabled
    }

    fn classes(&self) -> Vec<(String, String)> {
        self.classes.clone()
    }

    fn priority_classes(&self) -> Vec<PriorityClass> {
        self.priority_classes.clone()
    }

    fn policy(&self) -> BackgroundPolicy {
        self.policy
    }

    fn now(&self) -> u64 {
        self.now
    }
}

impl PriorityProcs for Fake {
    fn procs(&self) -> Option<Vec<EnvProc>> {
        self.procs.clone()
    }

    fn extra_protected(&self) -> Vec<u32> {
        self.extra.clone()
    }

    fn previous(&self) -> PriorityReport {
        self.previous.clone()
    }
}

impl PriorityEffects for Fake {
    fn renice(&mut self, nice: i32, pids: &[u32]) {
        let mut cmd = vec!["renice".to_owned(), nice.to_string(), "-p".to_owned()];
        cmd.extend(pids.iter().map(u32::to_string));
        self.commands.push(cmd);
    }

    fn background(&mut self, pid: u32, on: bool) {
        let flag = if on { "-b" } else { "-B" };
        self.commands.push(
            ["taskpolicy", flag, "-p"]
                .into_iter()
                .map(str::to_owned)
                .chain([pid.to_string()])
                .collect(),
        );
    }

    fn write(&mut self, report: &PriorityReport) {
        self.written.push(report.clone());
    }
}

#[test]
fn whole_passes_match_ts() {
    let all = cases();
    let defaults = PriorityClass::from_config(&all["classes"][0]["classes"]);
    for c in all["apply"].as_array().expect("list") {
        let i = &c["input"];
        let mut fake = Fake {
            enabled: i["enabled"].as_bool().expect("bool"),
            procs: i["procs"].as_array().map(|_| procs(&i["procs"])),
            classes: i["classes"]
                .as_array()
                .expect("list")
                .iter()
                .map(|p| {
                    (
                        p[0].as_str().expect("ws").to_owned(),
                        p[1].as_str().expect("class").to_owned(),
                    )
                })
                .collect(),
            priority_classes: defaults.clone(),
            extra: pids(&i["extra"]),
            previous: serde_json::from_value(i["previous"].clone()).expect("previous"),
            policy: if i["policy"] == "darwin" {
                BackgroundPolicy::Darwin
            } else {
                BackgroundPolicy::None
            },
            now: i["now"].as_u64().expect("now"),
            commands: Vec::new(),
            written: Vec::new(),
        };
        let result = apply_priority(&mut fake);
        let got = json!({"result": result, "commands": fake.commands, "written": fake.written});
        let want =
            json!({"result": c["result"], "commands": c["commands"], "written": c["written"]});
        assert_eq!(got, want, "{}", c["name"]);
    }
}
