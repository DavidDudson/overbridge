//! Parity with the TypeScript implementation: `tests/fixtures/golden.json` was generated from
//! `src/proc*.ts` and is now edited by hand, so every value here is one the TS code produced.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    reason = "a malformed fixture should panic with its message"
)]

use std::collections::{HashMap, HashSet};

use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::parse;
use ob_proc::tree::{self, LiveHostInput, OrphanInput, WorkspacePidsInput};
use ob_proc::usage::{self, SubagentNode, UsageInput, UsageSnapshot};
use pretty_assertions::assert_eq;
use serde::Serialize;
use serde_json::{Number, Value};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/golden.json")).expect("golden.json parses")
}

/// JSON numbers as f64, so `40` (TS) equals `40.0` (serde of an f64).
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => n
            .as_f64()
            .and_then(Number::from_f64)
            .map_or(Value::Null, Value::Number),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
        other => other,
    }
}

fn val<T: Serialize>(v: &T) -> Value {
    norm(serde_json::to_value(v).expect("serializes"))
}

fn str_arg(args: &Value, i: usize) -> &str {
    args[i].as_str().expect("string arg")
}

fn cases(f: &Value, parser: &str) -> Vec<(Value, Value)> {
    f["parsers"][parser]
        .as_array()
        .expect("cases")
        .iter()
        .map(|c| (c["args"].clone(), norm(c["out"].clone())))
        .collect()
}

#[test]
fn parsers_match_ts() {
    let f = fixture();
    let run = |name: &str, each: &dyn Fn(&Value) -> Value| {
        let list = cases(&f, name);
        assert!(!list.is_empty(), "{name} has cases");
        for (args, want) in list {
            assert_eq!(each(&args), want, "{name} {args}");
        }
    };
    run("parseStat", &|a| {
        val(&parse::parse_stat(
            a[0].as_u64().expect("pid") as u32,
            str_arg(a, 1),
        ))
    });
    run("parsePsLine", &|a| {
        val(&parse::parse_ps_line(str_arg(a, 0)))
    });
    run("parseCpuTime", &|a| {
        val(&parse::parse_cpu_time(str_arg(a, 0)))
    });
    run("parseGroupLine", &|a| {
        val(&parse::parse_group_line(str_arg(a, 0)))
    });
    run("parseEnvPsLine", &|a| {
        val(&parse::parse_env_ps_line(str_arg(a, 0), str_arg(a, 1)))
    });
    run("parseInfoPsLine", &|a| {
        val(&parse::parse_info_ps_line(str_arg(a, 0), &PROC_ENV_NAMES))
    });
    run("withoutEnv", &|a| val(&parse::without_env(str_arg(a, 0))));
    run("shortLabel", &|a| val(&usage::short_label(str_arg(a, 0))));
    run("muxHostOf", &|a| {
        let p: ProcInfo = serde_json::from_value(a[0].clone()).expect("proc");
        val(&tree::mux_host_of(&p))
    });
}

fn procs_of(v: &Value) -> Vec<ProcInfo> {
    serde_json::from_value(v.clone()).expect("procs")
}

fn opt_pid(v: &Value) -> Option<u32> {
    v.as_u64().map(|n| u32::try_from(n).expect("pid"))
}

fn strings(v: &Value) -> HashSet<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|s| s.as_str().expect("string").to_owned())
        .collect()
}

#[test]
fn usage_snapshots_match_ts() {
    let f = fixture();
    let list = f["usage"].as_array().expect("usage cases");
    assert!(list.len() >= 5);
    for case in list {
        let input = &case["input"];
        let procs = procs_of(&input["procs"]);
        let known = strings(&input["known"]);
        let table: HashMap<String, Vec<SubagentNode>> =
            serde_json::from_value(input["subagents"].clone()).expect("subagents");
        let previous: Option<UsageSnapshot> =
            serde_json::from_value(input["previous"].clone()).expect("previous");
        let subagents = |ws: &str| table.get(ws).cloned().unwrap_or_default();
        let snapshot = usage::usage_snapshot(&UsageInput {
            procs: &procs,
            root: input["root"].as_str().expect("root"),
            server_pid: opt_pid(&input["serverPid"]),
            live_host: opt_pid(&input["liveHost"]),
            known: &known,
            subagents: &subagents,
            previous: previous.as_ref(),
            now: input["now"].as_f64().expect("now"),
        });
        assert_eq!(
            val(&snapshot),
            norm(case["out"].clone()),
            "usage case {}",
            case["name"]
        );
    }
}

#[test]
fn tree_reads_match_ts() {
    let f = fixture();
    for case in f["tree"].as_array().expect("tree cases") {
        let input = &case["input"];
        let procs = procs_of(&input["procs"]);
        let root = input["root"].as_str().expect("root");
        let known = strings(&input["known"]);
        let holds = strings(&input["holds"]);
        let keep: HashSet<u32> = input["keep"]
            .as_array()
            .expect("keep")
            .iter()
            .filter_map(opt_pid)
            .collect();
        let name = &case["name"];

        let owners: HashMap<String, String> = tree::workspace_owners(&procs)
            .into_iter()
            .map(|(p, w)| (p.to_string(), w))
            .collect();
        assert_eq!(val(&owners), norm(case["owners"].clone()), "owners {name}");

        let holds_workspace = |ws: &str| holds.contains(ws);
        let orphans = tree::orphan_procs(&OrphanInput {
            procs: &procs,
            root,
            known: &known,
            holds_workspace: &holds_workspace,
            keep: &keep,
        });
        assert_eq!(
            val(&orphans),
            norm(case["orphans"].clone()),
            "orphans {name}"
        );

        let ws = input["ws"].as_str().expect("ws");
        let pids = tree::workspace_pids(&WorkspacePidsInput {
            procs: &procs,
            root,
            ws,
            keep: &keep,
        });
        assert_eq!(
            val(&pids),
            norm(case["workspacePids"].clone()),
            "workspace pids {name}"
        );

        let session = input["session"].as_str().expect("session");
        let host = tree::live_host_of(&LiveHostInput {
            procs: &procs,
            root,
            session,
        });
        assert_eq!(
            val(&host),
            norm(case["liveHost"].clone()),
            "live host {name}"
        );
    }
}

#[test]
fn fixture_covers_the_interesting_groups() {
    let f = fixture();
    let names: HashSet<String> = f["usage"][0]["out"]["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|g| g["name"].as_str().expect("name").to_owned())
        .collect();
    for want in [
        "a",
        "@prs",
        "session tmux",
        "server",
        "stray tmux w (50)",
        "removed",
        "@root",
    ] {
        assert!(names.contains(want), "{want} in {names:?}");
    }
}
