//! `perf::compute` against the `perf.json` the TypeScript `computePerf` wrote over the same fixture set
//! (frozen; edit the files by hand). One case per view, so a mismatch names the view; `the_file_is_byte_equal` compares the whole file.

use std::fs;
use std::path::PathBuf;

use ob_history::deps::Deps;
use ob_history::perf;
use rstest::rstest;
use serde_json::Value;

const NOW: f64 = 1_760_000_000_000.0;
const LABELS: [&str; 4] = ["1h", "24h", "7d", "all"];

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join("perf")
}

fn load() -> anyhow::Result<(Value, Value)> {
    let dir = golden_dir();
    let deps: Deps = serde_json::from_str(&fs::read_to_string(dir.join("deps.json"))?)?;
    let want: Value = serde_json::from_str(&fs::read_to_string(dir.join("perf.json"))?)?;
    Ok((perf::compute(&dir.join("meta"), &deps, NOW)?, want))
}

/// The path of the first difference between two values, with both sides there.
fn first_diff(path: &str, got: &Value, want: &Value) -> Option<String> {
    match (got, want) {
        (Value::Object(group), Value::Object(weight)) => {
            for (kind, wv) in weight {
                let Some(gv) = group.get(kind) else {
                    return Some(format!("{path}.{kind}: missing, want {wv}"));
                };
                if let Some(data) = first_diff(&format!("{path}.{kind}"), gv, wv) {
                    return Some(data);
                }
            }
            group
                .keys()
                .find(|kind| !weight.contains_key(*kind))
                .map(|kind| format!("{path}.{kind}: unexpected"))
        }
        (Value::Array(group), Value::Array(weight)) => {
            for (idx, (gv, wv)) in group.iter().zip(weight).enumerate() {
                if let Some(data) = first_diff(&format!("{path}[{idx}]"), gv, wv) {
                    return Some(data);
                }
            }
            (group.len() != weight.len())
                .then(|| format!("{path}: {} items, want {}", group.len(), weight.len()))
        }
        _ => (got != want).then(|| format!("{path}: got {got}, want {want}")),
    }
}

fn pick(window: &Value, view: &str) -> Value {
    match view {
        "workspaces.summary" | "workspaces.stages" => {
            let key = view.rsplit('.').next().unwrap_or_default();
            Value::Array(
                window["workspaces"]
                    .as_array()
                    .map_or_else(Vec::new, |rows| {
                        rows.iter().map(|row| row[key].clone()).collect()
                    }),
            )
        }
        _ => window[view].clone(),
    }
}

#[rstest]
#[case("workspaces.summary")]
#[case("workspaces.stages")]
#[case("repos")]
#[case("dashboard")]
#[case("commands")]
#[case("prs")]
#[case("cycles")]
#[case("pressure")]
#[case("stages")]
#[case("reclaims")]
#[case("denials")]
#[case("errors")]
#[case("reviews")]
#[case("usage")]
#[case("machine")]
#[case("limits")]
fn the_view_matches_typescript(#[case] view: &str) -> anyhow::Result<()> {
    let (got, want) = load()?;
    for label in LABELS {
        let diff = first_diff(
            &format!("{label}.{view}"),
            &pick(&got["windows"][label], view),
            &pick(&want["windows"][label], view),
        );
        assert!(diff.is_none(), "{}", diff.unwrap_or_default());
    }
    Ok(())
}

#[test]
fn idle_matches_typescript() -> anyhow::Result<()> {
    let (got, want) = load()?;
    assert_eq!(got["idle"], want["idle"]);
    assert_eq!(got["idleDays"], want["idleDays"]);
    Ok(())
}

#[test]
fn the_file_is_byte_equal() -> anyhow::Result<()> {
    let (got, _) = load()?;
    let want = fs::read_to_string(golden_dir().join("perf.json"))?;
    assert!(serde_json::to_string(&got)? == want, "perf.json differs");
    Ok(())
}

#[test]
fn the_command_writes_the_golden_bytes_at_mode_0600_and_leaves_no_scratch() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = golden_dir();
    let out = tempfile::tempdir()?;
    let target = out.path().join("perf.json");
    ob_history::perf_cmd::run(&ob_history::perf_cmd::Request {
        meta: dir.join("meta"),
        deps: dir.join("deps.json"),
        now_ms: NOW,
        out: target.clone(),
    })?;
    assert_eq!(
        fs::read_to_string(&target)?,
        fs::read_to_string(dir.join("perf.json"))?
    );
    assert_eq!(fs::metadata(&target)?.permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_dir(out.path())?.count(), 1);
    Ok(())
}

#[test]
fn a_malformed_deps_file_fails_and_writes_nothing() -> anyhow::Result<()> {
    let dir = golden_dir();
    let out = tempfile::tempdir()?;
    let deps = out.path().join("deps.json");
    fs::write(&deps, "{\"prices\": 3")?;
    let target = out.path().join("perf.json");
    let run = ob_history::perf_cmd::run(&ob_history::perf_cmd::Request {
        meta: dir.join("meta"),
        deps,
        now_ms: NOW,
        out: target.clone(),
    });
    assert!(run.is_err());
    assert!(!target.exists());
    Ok(())
}

#[test]
fn tasks_are_live_counts_then_the_last_record_of_each_removed_workspace() {
    let dir = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let history = dir.path().join("history");
    fs::create_dir_all(&history).unwrap_or_else(|err| panic!("{err}"));
    let record = |at: f64, left: u64| {
        format!(
            "{{\"kind\":\"tasks\",\"at\":{at},\"counts\":{{\"left\":{left},\"blocked\":0,\"acsMet\":0,\"acsSkipped\":0,\"acsOpen\":0}}}}\n"
        )
    };
    for (ws, text) in [
        ("live", record(NOW, 9)),
        ("gone", record(NOW - 2.0, 5) + &record(NOW - 1.0, 4)),
        ("old", record(NOW - 7_200_000.0, 3)),
    ] {
        fs::write(history.join(format!("{ws}.jsonl")), text).unwrap_or_else(|err| panic!("{err}"));
    }
    let deps: Deps = serde_json::from_value(serde_json::json!({
        "usageGapMs": 1,
        "prices": null,
        "maxParallel": null,
        "workingHours": null,
        "idleDays": 7,
        "tasks": {
            "live": {"left": 2, "blocked": 1, "acsMet": 1, "acsSkipped": 0, "acsOpen": 3},
            "none": null,
        },
    }))
    .unwrap_or_else(|err| panic!("{err}"));

    let views = perf::compute(dir.path(), &deps, NOW).unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(
        views["windows"]["1h"]["tasks"],
        serde_json::json!([
            {"ws": "live", "left": 2, "blocked": 1, "acsMet": 1, "acsSkipped": 0, "acsOpen": 3, "removed": false},
            {"ws": "gone", "left": 4, "blocked": 0, "acsMet": 0, "acsSkipped": 0, "acsOpen": 0, "removed": true},
        ])
    );
}
