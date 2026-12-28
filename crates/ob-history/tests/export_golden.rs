//! Pins `stats export` to `golden/export/*.jsonl` over the perf fixture. One case per flag
//! combination, so a mismatch names it and the first differing line and path.

use std::fs;
use std::path::PathBuf;

use ob_history::deps::Deps;
use ob_history::export::{self, Input, Workspace};
use ob_history::{series, store};
use rstest::rstest;
use serde_json::Value;

const NOW: f64 = 1_760_000_000_000.0;

fn perf_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join("perf")
}

/// The path of the first difference between two values, with both sides there.
fn first_diff(path: &str, got: &Value, want: &Value) -> Option<String> {
    match (got, want) {
        (Value::Object(group), Value::Object(weight)) => {
            for (key, wv) in weight {
                let Some(gv) = group.get(key) else {
                    return Some(format!("{path}.{key}: missing, want {wv}"));
                };
                if let Some(data) = first_diff(&format!("{path}.{key}"), gv, wv) {
                    return Some(data);
                }
            }
            if group.keys().ne(weight.keys()) {
                return Some(format!(
                    "{path}: keys {:?}, want {:?}",
                    group.keys().collect::<Vec<_>>(),
                    weight.keys().collect::<Vec<_>>()
                ));
            }
            None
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

fn export_text(
    ws: Option<&str>,
    hours: Option<f64>,
    full_commands: bool,
) -> anyhow::Result<String> {
    let dir = perf_dir();
    let meta = dir.join("meta");
    let deps: Deps = serde_json::from_str(&fs::read_to_string(dir.join("deps.json"))?)?;
    let history = meta.join("history");
    let known = store::workspaces(&history);
    let names: Vec<String> = ws.map_or_else(|| known.clone(), |weight| vec![weight.to_owned()]);
    let all: Vec<Vec<ob_history::record::Record>> = names
        .iter()
        .map(|num| store::read_records(&history, num, 0.0))
        .collect();
    let series = series::read(&meta.join("usage-history"));
    let errors = store::read_records(&meta.join("engine-errors"), "@engine", 0.0);
    let since = hours.map(|head| head.mul_add(-3_600_000.0, NOW));
    let linked = |num: &str| deps.links.get(num);
    let workspaces: Vec<Workspace<'_>> = names
        .iter()
        .zip(&all)
        .map(|(num, first)| Workspace {
            ws: num,
            all: first,
            links: linked(num),
            idle: export::idle_of(
                first,
                linked(num),
                NOW,
                deps.idle_days,
                deps.claims.iter().any(|ch| &ch.ws == num),
            ),
        })
        .collect();
    let lines = export::build(&Input {
        workspaces,
        prices: deps.prices.as_ref(),
        max_parallel: deps.max_parallel,
        now: NOW,
        since,
        generator: Some("overbridge test"),
        full_commands,
        listed: None,
        usage: Some((&series, deps.usage_gap_ms)),
        errors: Some(&errors),
    });
    Ok(lines.iter().fold(String::new(), |mut text, line| {
        text.push_str(&line.to_string());
        text.push('\n');
        text
    }))
}

#[rstest]
#[case("full", None, None, false)]
#[case("ws", Some("alpha"), None, false)]
#[case("hours", None, Some(48.0), false)]
#[case("full-commands", None, None, true)]
fn the_export_matches_typescript(
    #[case] name: &str,
    #[case] ws: Option<&str>,
    #[case] hours: Option<f64>,
    #[case] full: bool,
) -> anyhow::Result<()> {
    let got = export_text(ws, hours, full)?;
    let want = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("golden")
            .join("export")
            .join(format!("{name}.jsonl")),
    )?;
    for (idx, (group, weight)) in got.lines().zip(want.lines()).enumerate() {
        if group != weight {
            let diff = first_diff(
                "",
                &serde_json::from_str(group)?,
                &serde_json::from_str(weight)?,
            );
            panic!(
                "{name} line {}: {}",
                idx.saturating_add(1),
                diff.unwrap_or_else(|| "same value, different text".to_owned())
            );
        }
    }
    assert_eq!(
        got.lines().count(),
        want.lines().count(),
        "{name}: line count"
    );
    assert!(got == want, "{name}: byte difference");
    Ok(())
}

#[test]
fn a_reused_check_exports_as_other_with_its_outcome() -> anyhow::Result<()> {
    let all = vec![serde_json::from_value::<ob_history::record::Record>(
        serde_json::json!({
            "kind": "check-reuse", "at": NOW, "repo": "web", "command": "test",
            "full": "test --token x", "cls": "test", "outcome": "replayed",
        }),
    )?];
    let lines = export::build(&Input {
        workspaces: vec![Workspace {
            ws: "a",
            all: &all,
            links: None,
            idle: export::idle_of(&all, None, NOW, 1.0, false),
        }],
        prices: None,
        max_parallel: None,
        now: NOW,
        since: None,
        generator: None,
        listed: None,
        full_commands: false,
        usage: None,
        errors: None,
    });
    let test = lines
        .iter()
        .find_map(|line| line.pointer("/results/tests/0"));

    assert_eq!(
        test.map(|test| (&test["status"], &test["extra"])),
        Some((
            &serde_json::json!("other"),
            &serde_json::json!({
                "cls": "test", "command": "test", "exit": 1, "outcome": "replayed",
                "queue_ms": 0, "killed": false
            })
        ))
    );

    Ok(())
}
