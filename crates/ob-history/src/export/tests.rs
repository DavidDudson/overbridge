use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;

/// Trace and span ids are a prefix of the lowercase SHA-256 hex (FIPS 180-2 vector for `abc`).
#[test]
fn hex_is_a_sha256_prefix() {
    assert_eq!(hex("abc", 16), "ba7816bf8f01cfea");
    assert_eq!(
        hex("abc", 64),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

/// The records of one workspace, read the way the command reads them.
fn load(lines: &[&str]) -> Vec<Record> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("w.jsonl"), lines.join("\n") + "\n").unwrap();
    store::read_records(dir.path(), "w", 0.0)
}

fn input(all: &[Record], now: f64) -> Input<'_> {
    Input {
        workspaces: vec![Workspace {
            ws: "w",
            all,
            links: None,
            idle: None,
        }],
        prices: None,
        max_parallel: None,
        now,
        since: None,
        generator: None,
        listed: None,
        full_commands: false,
        usage: None,
        errors: None,
    }
}

/// The first key of each line: its type.
fn kinds(lines: &[Value]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|length| length.as_object()?.keys().next().cloned())
        .collect()
}

fn attr<'a>(attributes: &'a Value, key: &str) -> Option<&'a Value> {
    attributes
        .as_array()?
        .iter()
        .find(|left| left["key"] == key)
        .map(|left| &left["value"])
}

const TURN: [&str; 3] = [
    r#"{"at":180000,"kind":"claude","event":"UserPromptSubmit","session":"s1"}"#,
    r#"{"at":240000,"kind":"claude","event":"Stop","session":"s1"}"#,
    r#"{"at":240000,"kind":"usage","input":1000000,"output":100000,"cacheCreate":0,"cacheCreate1h":0,"cacheRead":0,"thinking":0,"calls":2,"webSearch":0,"webFetch":0,"models":{"model-a":2},"lastContext":1000,"peakContext":1000,"sidechainCalls":0}"#,
];

fn prices() -> Prices {
    serde_json::from_value(json!({"model-a": {"input": 3, "output": 15, "cacheWrite5m": 3.75, "cacheWrite1h": 6, "cacheRead": 0.3}})).unwrap()
}

fn resource(lines: &[Value]) -> Value {
    let trace = lines
        .iter()
        .find(|length| length.get("resourceSpans").is_some())
        .unwrap();
    trace["resourceSpans"][0]["resource"]["attributes"].clone()
}

#[rstest]
#[case::the_start_of_time(0.0, "1970-01-01T00:00:00.000Z")]
#[case::millis(1_234.0, "1970-01-01T00:00:01.234Z")]
#[case::a_leap_day(951_782_400_000.0, "2000-02-29T00:00:00.000Z")]
#[case::the_fixture_clock(1_760_000_000_000.0, "2025-10-09T08:53:20.000Z")]
fn iso_is_to_iso_string(#[case] ms: f64, #[case] want: &str) {
    assert_eq!(iso(ms), want);
}

#[test]
fn a_denial_per_case_cut_to_the_window() {
    let denial = |at: u32| {
        format!(
            r#"{{"at":{at},"kind":"denial","source":"guard","tool":"Bash","rule":"guard:branch-changes-go-through-overbridge-checkout","reason":"branch changes go through `overbridge checkout`"}}"#
        )
    };
    let all = load(&[&denial(100_000), &denial(200_000)]);
    let mut it = input(&all, 1_000_000.0);
    it.since = Some(150_000.0);
    let lines = build(&it);

    assert_eq!(
        lines.first(),
        Some(
            &json!({"overbridge_export_version": 1, "type": "manifest", "exported_at": "1970-01-01T00:16:40.000Z", "workspaces": ["w"], "since": "1970-01-01T00:02:30.000Z"})
        )
    );
    assert_eq!(
        lines
            .iter()
            .filter(|length| length.get("denial").is_some())
            .collect::<Vec<_>>(),
        vec![&json!({"denial": {
            "source": "guard",
            "rule": "guard:branch-changes-go-through-overbridge-checkout",
            "reason": "branch changes go through `overbridge checkout`",
            "count": 1,
            "workspaces": 1,
            "workspace_names": ["w"],
            "tools": ["Bash"],
            "command_classes": [],
            "first_seen": "1970-01-01T00:03:20.000Z",
            "last_seen": "1970-01-01T00:03:20.000Z",
        }})]
    );
}

#[test]
fn error_lines_come_from_the_engine_records_only() {
    let dir = tempfile::tempdir().unwrap();
    let line = |at: u32, fp: &str, count: u32, extra: &str| {
        format!(
            r#"{{"kind":"engine-error","at":{at},"fp":"{fp}","component":"server","message":"boom {fp}","count":{count}{extra}}}"#
        )
    };
    std::fs::write(
        dir.path().join("@engine.jsonl"),
        [
            line(10, "a", 1, ""),
            line(20, "a", 4, r#","ws":"w1""#),
            line(5, "old", 1, ""),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();
    let errors = store::read_records(dir.path(), "@engine", 0.0);
    let mut it = input(&[], 1000.0);
    it.workspaces.clear();
    let without = build(&it);

    it.errors = Some(&errors);
    let with = build(&it);

    assert_eq!(kinds(&without), ["overbridge_export_version"]);
    assert_eq!(
        kinds(&with),
        ["overbridge_export_version", "error", "error"]
    );
    assert_eq!(with[1]["error"]["fingerprint"], "a");
    assert_eq!(with[1]["error"]["count"], 5);
    assert_eq!(with[1]["error"]["workspace_names"], json!(["w1"]));
    assert_eq!(with[1]["error"]["first_seen"], "1970-01-01T00:00:00.010Z");
}

#[test]
fn only_the_last_stage_is_open_and_a_merge_never_is() {
    let stage = |at: u32, string: &str, from: &str| {
        format!(r#"{{"kind":"stage","at":{at},"stage":"{string}","cell":"running"{from}}}"#)
    };
    let from = |string: &str| format!(r#","from":"{string}""#);
    let open = |all: &[Record], now: f64| -> Vec<(String, bool, f64)> {
        build(&input(all, now))
            .iter()
            .filter_map(|length| length.get("stage"))
            .map(|string| {
                (
                    string["stage"].as_str().unwrap().to_owned(),
                    string["open"].as_bool().unwrap(),
                    string["wall_ms"].as_f64().unwrap(),
                )
            })
            .collect()
    };
    let running = load(&[
        &stage(0, "implement", ""),
        TURN[0],
        &stage(60_000, "ci", &from("implement")),
    ]);
    let merged = load(&[&stage(0, "ci", ""), &stage(10_000, "merged", &from("ci"))]);

    assert_eq!(
        open(&running, 100_000.0),
        [
            ("implement".to_owned(), false, 60_000.0),
            ("ci".to_owned(), true, 40_000.0)
        ]
    );
    assert_eq!(
        open(&merged, 100_000.0).last(),
        Some(&("merged".to_owned(), false, 0.0))
    );
    assert_eq!(
        open(&merged, 10_000.0).last(),
        Some(&("merged".to_owned(), false, 0.0))
    );
}

#[test]
fn cost_needs_prices_and_idle_comes_from_the_caller() {
    let all = load(&TURN);
    let mut it = input(&all, 1.0);
    let unpriced = serde_json::to_string(&build(&it)).unwrap();

    let priced = prices();
    it.prices = Some(&priced);
    it.workspaces[0].idle = Some((9.0, true));
    let lines = build(&it);
    let spans = &lines[1]["resourceSpans"][0]["scopeSpans"][0]["spans"];
    let turn = spans
        .as_array()
        .unwrap()
        .iter()
        .find(|string| string["name"] == "invoke_agent")
        .unwrap();
    let res = resource(&lines);

    assert!(
        !unpriced.contains("overbridge.cost.usd"),
        "no prices, no cost"
    );
    assert_eq!(
        attr(&turn["attributes"], "overbridge.cost.usd"),
        Some(&json!({"doubleValue": 4.5}))
    );
    assert_eq!(
        attr(&res, "overbridge.cost.usd"),
        Some(&json!({"doubleValue": 4.5}))
    );
    assert_eq!(
        attr(&res, "overbridge.idle.days"),
        Some(&json!({"doubleValue": 9}))
    );
    assert_eq!(
        attr(&res, "overbridge.idle.candidate"),
        Some(&json!({"boolValue": true}))
    );
}

#[test]
fn a_run_that_waited_reports_its_queue_depth_and_cap_wait() {
    let all = load(&[
        r#"{"kind":"check","at":40000,"repo":"app","command":"x","cls":"other","queuedMs":5000,"runMs":10000,"exit":0}"#,
    ]);
    let mut it = input(&all, 1.0);
    it.max_parallel = Some(1.0);
    let lines = build(&it);
    let extra = &lines[1]["results"]["tests"][0]["extra"];

    assert_eq!(extra["queue_ms"], 5000);
    assert_eq!(extra["queue_depth"], 0);
    assert_eq!(extra["cap_wait_ms"], 0);
}

#[test]
fn a_run_reports_how_it_ran_and_what_the_asking_turn_was_doing() {
    let all = load(&[
        r#"{"kind":"turn","at":30000,"startedAt":1000,"category":"fixing CI"}"#,
        r#"{"kind":"check","at":40000,"repo":"app","command":"x","cls":"other","queuedMs":5000,"runMs":10000,"exit":0,"mode":"changed","detached":true}"#,
    ]);
    let lines = build(&input(&all, 1.0));
    let extra = &lines[1]["results"]["tests"][0]["extra"];

    assert_eq!(extra["run_mode"], "changed");
    assert_eq!(extra["detached"], true);
    assert_eq!(extra["turn_category"], "fixing CI");
}
