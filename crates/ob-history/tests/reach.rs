//! The time to reach each stage over history files.

use std::fs;

use anyhow::Context as _;
use ob_history::deps::Deps;
use ob_history::perf;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

/// Thu 9 Oct 2025 08:53:20 UTC.
const NOW: f64 = 1_760_000_000_000.0;
const HOUR: f64 = 3_600_000.0;

/// The workspace entering `stage`, `ago` hours before now.
fn stage(ago: f64, stage: &str) -> String {
    json!({"at": ago.mul_add(-HOUR, NOW), "kind": "stage", "stage": stage}).to_string()
}

fn removed(ago: f64) -> String {
    json!({"at": ago.mul_add(-HOUR, NOW), "kind": "removed"}).to_string()
}

/// `(stage, mean hours, count)` of each reach series over the last day, with `listed` still in `state.json`.
fn reach(
    workspaces: &[(&str, Vec<String>)],
    listed: &[&str],
) -> anyhow::Result<Vec<(String, f64, i64)>> {
    let meta = tempfile::tempdir()?;
    fs::create_dir_all(meta.path().join("history"))?;
    for (ws, lines) in workspaces {
        fs::write(
            meta.path().join("history").join(format!("{ws}.jsonl")),
            lines.join("\n") + "\n",
        )?;
    }
    let deps: Deps = serde_json::from_value(json!({
        "prices": null, "maxParallel": null, "usageGapMs": 1, "workingHours": null,
        "idleDays": 7, "listed": listed,
    }))?;
    let views = perf::compute(meta.path(), &deps, NOW)?;
    let series = views
        .pointer("/windows/24h/trends/reach")
        .and_then(Value::as_array)
        .context("no reach")?;

    Ok(series
        .iter()
        .map(|one| {
            (
                one["stage"].as_str().unwrap_or("").to_owned(),
                one["meanMs"].as_f64().unwrap_or(-1.0) / HOUR,
                one["count"].as_i64().unwrap_or(-1),
            )
        })
        .collect())
}

fn row(stage: &str, hours: f64, count: i64) -> (String, f64, i64) {
    (stage.to_owned(), hours, count)
}

#[rstest]
#[case::re_entering_keeps_the_first_time(
    &[("a", vec![stage(5.0, "plan"), stage(4.0, "implement"), stage(1.0, "plan")])],
    &[row("plan", 0.0, 1), row("implement", 1.0, 1)]
)]
#[case::a_skipped_stage_is_not_a_zero(
    &[
        ("a", vec![stage(5.0, "plan"), stage(2.0, "pr")]),
        ("b", vec![stage(5.0, "plan")]),
    ],
    &[row("plan", 0.0, 2), row("pr", 3.0, 1)]
)]
#[case::unknown_is_left_out_and_times_start_at_the_first_record(
    &[("a", vec![stage(5.0, "unknown"), stage(3.0, "ci")])],
    &[row("ci", 2.0, 1)]
)]
#[case::a_name_used_again_after_removal_starts_over(
    &[("a", vec![stage(9.0, "plan"), stage(8.0, "pr"), removed(7.0), stage(3.0, "plan"), stage(1.0, "pr")])],
    &[row("plan", 0.0, 2), row("pr", 1.5, 2)]
)]
fn times_the_first_entry_into_each_stage(
    #[case] workspaces: &[(&str, Vec<String>)],
    #[case] expected: &[(String, f64, i64)],
) -> anyhow::Result<()> {
    assert_eq!(reach(workspaces, &[])?, expected);
    Ok(())
}

#[test]
fn a_listed_workspace_counts_only_its_removed_predecessor() -> anyhow::Result<()> {
    let records = vec![stage(9.0, "plan"), removed(7.0), stage(3.0, "pr")];

    assert_eq!(reach(&[("a", records)], &["a"])?, [row("plan", 0.0, 1)]);
    Ok(())
}
