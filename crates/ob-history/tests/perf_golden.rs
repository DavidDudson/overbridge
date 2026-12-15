//! `perf::compute` against the `perf.json` the TypeScript `computePerf` wrote over the same fixture set
//! (regenerate with `TZ=UTC bun tools/perf-golden.ts`). One case per view, so a port lands one view at a time; the last test compares bytes.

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
    Ok((perf::compute(&dir.join("meta"), &deps, NOW), want))
}

/// The path of the first difference between two values, with both sides there.
fn first_diff(path: &str, got: &Value, want: &Value) -> Option<String> {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => {
            for (k, wv) in w {
                match g.get(k) {
                    Some(gv) => {
                        if let Some(d) = first_diff(&format!("{path}.{k}"), gv, wv) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{k}: missing, want {wv}")),
                }
            }
            g.keys()
                .find(|k| !w.contains_key(*k))
                .map(|k| format!("{path}.{k}: unexpected"))
        }
        (Value::Array(g), Value::Array(w)) => {
            for (i, (gv, wv)) in g.iter().zip(w).enumerate() {
                if let Some(d) = first_diff(&format!("{path}[{i}]"), gv, wv) {
                    return Some(d);
                }
            }
            (g.len() != w.len()).then(|| format!("{path}: {} items, want {}", g.len(), w.len()))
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
                        rows.iter().map(|r| r[key].clone()).collect()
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
