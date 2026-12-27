//! `tests/fixtures/golden.json` is edited by hand, with its test.

use std::collections::{BTreeMap, HashMap, HashSet};

use ob_proc::model::{PROC_ENV_NAMES, ProcInfo};
use ob_proc::parse;
use ob_proc::tree::{self, LiveHostInput, OrphanInput, WorkspacePidsInput};
use ob_proc::usage::{self, SubagentNode};
use pretty_assertions::assert_eq;
use serde::Serialize;
use serde_json::{Number, Value};

/// Null when it does not parse: every test then fails on its own non-empty checks.
fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/golden.json")).unwrap_or(Value::Null)
}

/// So `40` equals `40.0`.
fn norm(value: Value) -> Value {
    match value {
        Value::Number(num) => num
            .as_f64()
            .and_then(Number::from_f64)
            .map_or(Value::Null, Value::Number),
        Value::Array(args) => Value::Array(args.into_iter().map(norm).collect()),
        Value::Object(obj) => Value::Object(
            obj.into_iter()
                .map(|(key, value)| (key, norm(value)))
                .collect(),
        ),
        other @ (Value::Null | Value::Bool(_) | Value::String(_)) => other,
    }
}

fn val<Item: Serialize>(value: &Item) -> Value {
    serde_json::to_value(value).map_or(Value::Null, norm)
}

fn str_arg(args: &Value, index: usize) -> &str {
    args.get(index).and_then(Value::as_str).unwrap_or_default()
}

fn cases(fixture: &Value, parser: &str) -> Vec<(Value, Value)> {
    fixture
        .get("parsers")
        .and_then(|parsers| parsers.get(parser))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|case| (case["args"].clone(), norm(case["out"].clone())))
        .collect()
}

#[test]
fn parsers_match_ts() {
    let fixture = fixture();
    let run = |name: &str, each: &dyn Fn(&Value) -> Value| {
        let list = cases(&fixture, name);
        assert!(!list.is_empty(), "{name} has cases");
        for (args, want) in list {
            assert_eq!(each(&args), want, "{name} {args}");
        }
    };
    run("parseStat", &|args| {
        val(&parse::proc_stat(
            u32::try_from(args[0].as_u64().expect("pid")).expect("pid fits u32"),
            str_arg(args, 1),
        ))
    });
    run("parsePsLine", &|args| {
        val(&parse::ps_line(str_arg(args, 0)))
    });
    run("parseCpuTime", &|args| {
        val(&parse::cpu_time(str_arg(args, 0)))
    });
    run("parseGroupLine", &|args| {
        val(&parse::group_line(str_arg(args, 0)))
    });
    run("parseEnvPsLine", &|args| {
        val(&parse::env_ps_line(str_arg(args, 0), str_arg(args, 1)))
    });
    run("parseInfoPsLine", &|args| {
        val(&parse::info_ps_line(str_arg(args, 0), &PROC_ENV_NAMES))
    });
    run("withoutEnv", &|args| {
        val(&parse::without_env(str_arg(args, 0)))
    });
    run("shortLabel", &|args| {
        val(&usage::short_label(str_arg(args, 0)))
    });
    run("muxHostOf", &|args| {
        let proc: ProcInfo = serde_json::from_value(args[0].clone()).expect("proc");
        val(&tree::mux_host_of(&proc))
    });
}

fn procs_of(value: &Value) -> Vec<ProcInfo> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

fn opt_pid(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|num| u32::try_from(num).ok())
}

fn strings(value: &Value) -> HashSet<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

#[test]
fn usage_snapshots_match_ts() {
    let fixture = fixture();
    let list = fixture["usage"].as_array().expect("usage cases");
    assert!(list.len() >= 5);
    for case in list {
        let input = &case["input"];
        let procs = procs_of(&input["procs"]);
        let known = strings(&input["known"]);
        let table: HashMap<String, Vec<SubagentNode>> =
            serde_json::from_value(input["subagents"].clone()).expect("subagents");
        let previous: Option<usage::Snapshot> =
            serde_json::from_value(input["previous"].clone()).expect("previous");
        let subagents = |ws: &str| table.get(ws).cloned().unwrap_or_default();
        let snapshot = usage::snapshot(&usage::Input {
            procs: &procs,
            root: input["root"].as_str().expect("root"),
            server_pid: opt_pid(&input["serverPid"]),
            live_host: opt_pid(&input["liveHost"]),
            known: &known,
            subagents: &subagents,
            previous: previous.as_ref(),
            gpu: None,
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
fn a_process_gpu_share_counts_for_its_group_alone_and_none_without_a_reading() {
    let fixture = fixture();
    let input = &fixture["usage"][0]["input"];
    let procs = procs_of(&input["procs"]);
    let known = strings(&input["known"]);
    let shares = |gpu: Option<&BTreeMap<u32, f64>>| {
        usage::snapshot(&usage::Input {
            procs: &procs,
            root: input["root"].as_str().expect("root"),
            server_pid: opt_pid(&input["serverPid"]),
            live_host: opt_pid(&input["liveHost"]),
            known: &known,
            subagents: &|_| Vec::new(),
            previous: None,
            gpu,
            now: 0.0,
        })
        .groups
        .into_iter()
        .map(|group| group.gpu_percent)
        .collect::<Vec<_>>()
    };
    let first = shares(Some(&BTreeMap::new()));
    let member = usage::snapshot(&usage::Input {
        procs: &procs,
        root: input["root"].as_str().expect("root"),
        server_pid: opt_pid(&input["serverPid"]),
        live_host: opt_pid(&input["liveHost"]),
        known: &known,
        subagents: &|_| Vec::new(),
        previous: None,
        gpu: None,
        now: 0.0,
    })
    .groups[0]
        .roots[0]
        .pid;

    let read = shares(Some(&BTreeMap::from([(member, 7.0)])));

    assert_eq!(first, vec![Some(0.0); first.len()]);
    assert_eq!(read[0], Some(7.0));
    assert_eq!(read[1..], vec![Some(0.0); first.len() - 1]);
    assert_eq!(shares(None), vec![None; first.len()]);
}

#[test]
fn tree_reads_match_ts() {
    let fixture = fixture();
    for case in fixture["tree"].as_array().expect("tree cases") {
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
            .map(|(proc, workspace)| (proc.to_string(), workspace))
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
    let fixture = fixture();
    let names: HashSet<String> = fixture["usage"][0]["out"]["groups"]
        .as_array()
        .expect("groups")
        .iter()
        .map(|group| group["name"].as_str().expect("name").to_owned())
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
