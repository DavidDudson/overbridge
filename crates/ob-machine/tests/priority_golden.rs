//! Golden cases in `proto/fixtures/priority/cases.json` (the source of truth, edited by hand when the rule changes).
use std::collections::HashSet;

use ob_machine::priority::{
    self, BackgroundPolicy, ClassTarget, armada_target, class_target, class_targets,
    protected_pids, workspace_of,
};
use ob_proc::model::EnvProc;
use pretty_assertions::assert_eq;
use serde_json::{Map, Value, json};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn cases() -> Res<Value> {
    let value: Value =
        serde_json::from_str(include_str!("../../../proto/fixtures/priority/cases.json"))?;
    for key in ["classes", "protected", "owners", "apply"] {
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

fn procs(value: &Value) -> Res<Vec<EnvProc>> {
    Ok(serde_json::from_value(value.clone())?)
}

fn pids(value: &Value) -> Res<Vec<u32>> {
    value
        .as_array()
        .ok_or("list")?
        .iter()
        .map(|item| -> Res<u32> { Ok(u32::try_from(item.as_u64().ok_or("pid")?)?) })
        .collect()
}

#[test]
fn class_targets_match_ts() -> Res<()> {
    for item in cases()?["classes"].as_array().ok_or("list")? {
        let classes = priority::Class::from_config(&item["classes"]);
        assert_eq!(
            serde_json::to_value(class_targets(&classes))?,
            item["targets"],
            "{}",
            item["name"]
        );
        for count in item["byName"].as_array().ok_or("list")? {
            let name = count["name"].as_str().ok_or("name")?;
            assert_eq!(
                serde_json::to_value(class_target(&classes, name))?,
                count["target"],
                "{} / {name:?}",
                item["name"]
            );
        }
    }
    Ok(())
}

#[test]
fn protected_processes_match_ts() -> Res<()> {
    let all = cases()?;
    let list = procs(&all["procs"])?;
    for item in all["protected"].as_array().ok_or("list")? {
        let mut got: Vec<u32> = protected_pids(&list, &pids(&item["extra"])?)
            .into_iter()
            .collect();
        got.sort_unstable();
        assert_eq!(got, pids(&item["protected"])?, "extra {}", item["extra"]);
    }
    Ok(())
}

#[test]
fn workspace_owners_match_ts() -> Res<()> {
    let all = cases()?;
    let list = procs(&all["procs"])?;
    for item in all["owners"].as_array().ok_or("list")? {
        let protected: HashSet<u32> = protected_pids(&list, &pids(&item["extra"])?);
        let got: Map<String, Value> = workspace_of(&list, &protected)
            .into_iter()
            .map(|(pid, ws)| (pid.to_string(), json!(ws)))
            .collect();
        assert_eq!(
            Value::Object(got),
            item["owners"],
            "extra {}",
            item["extra"]
        );
    }
    Ok(())
}

struct Fake {
    enabled: bool,
    procs: Option<Vec<EnvProc>>,
    classes: Vec<(String, String)>,
    priority_classes: Vec<priority::Class>,
    extra: Vec<u32>,
    previous: priority::Report,
    policy: BackgroundPolicy,
    now: u64,
    commands: Vec<Vec<String>>,
    written: Vec<priority::Report>,
}

impl priority::Config for Fake {
    fn enabled(&self) -> bool {
        self.enabled
    }

    fn classes(&self) -> Vec<(String, String, u32, u32)> {
        self.classes
            .iter()
            .map(|(ws, class)| (ws.clone(), class.clone(), 2, 0))
            .collect()
    }

    fn priority_classes(&self) -> Vec<priority::Class> {
        self.priority_classes.clone()
    }

    fn policy(&self) -> BackgroundPolicy {
        self.policy
    }

    fn now(&self) -> u64 {
        self.now
    }
}

impl priority::Procs for Fake {
    fn procs(&self) -> Option<Vec<EnvProc>> {
        self.procs.clone()
    }

    fn extra_protected(&self) -> Vec<u32> {
        self.extra.clone()
    }

    fn previous(&self) -> priority::Report {
        self.previous.clone()
    }
}

impl priority::Effects for Fake {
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

    fn write(&mut self, report: &priority::Report) {
        self.written.push(report.clone());
    }
}

#[test]
fn whole_passes_match_ts() -> Res<()> {
    let all = cases()?;
    let defaults = priority::Class::from_config(&all["classes"][0]["classes"]);
    for item in all["apply"].as_array().ok_or("list")? {
        let index = &item["input"];
        let mut fake = Fake {
            enabled: index["enabled"].as_bool().ok_or("bool")?,
            procs: index["procs"]
                .as_array()
                .map(|_| procs(&index["procs"]))
                .transpose()?,
            classes: index["classes"]
                .as_array()
                .ok_or("list")?
                .iter()
                .map(|entry| -> Res<(String, String)> {
                    Ok((
                        entry[0].as_str().ok_or("ws")?.to_owned(),
                        entry[1].as_str().ok_or("class")?.to_owned(),
                    ))
                })
                .collect::<Res<Vec<_>>>()?,
            priority_classes: defaults.clone(),
            extra: pids(&index["extra"])?,
            previous: serde_json::from_value(index["previous"].clone())?,
            policy: if index["policy"] == "darwin" {
                BackgroundPolicy::Darwin
            } else {
                BackgroundPolicy::None
            },
            now: index["now"].as_u64().ok_or("now")?,
            commands: Vec::new(),
            written: Vec::new(),
        };
        let result = priority::apply(&mut fake);
        let got = json!({"result": result, "commands": fake.commands, "written": fake.written});
        let want = json!({"result": item["result"], "commands": item["commands"], "written": item["written"]});
        assert_eq!(got, want, "{}", item["name"]);
    }
    Ok(())
}

#[test]
fn work_far_from_shipping_lags_by_less_than_a_class_step() {
    let lag = |behind| {
        let target = ClassTarget {
            name: "normal".to_owned(),
            nice: 8,
            background: false,
            lag: 0,
        };

        priority::closeness_target(target, behind).lag
    };

    assert_eq!([lag(0), lag(2), lag(4), lag(6), lag(99)], [0, 1, 2, 3, 3]);
}

#[test]
fn an_armada_priority_moves_the_class_nice_within_its_bounds() {
    let nice = |nice, armada| {
        let target = ClassTarget {
            name: "normal".to_owned(),
            nice,
            background: false,
            lag: 0,
        };

        armada_target(target, armada).nice
    };

    for (from, armada, want) in [(8, 1, 4), (8, 2, 8), (8, 3, 12), (4, 1, 1), (12, 99, 19)] {
        assert_eq!(nice(from, armada), want, "nice {from} at armada {armada}");
    }
}
