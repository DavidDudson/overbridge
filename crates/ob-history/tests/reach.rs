//! The time to reach each stage, the time spent in each and the cycle times over history files.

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

/// The `field` series of the last day's trends over the history files.
fn trends(
    workspaces: &[(&str, Vec<String>)],
    listed: &[&str],
    links: &Value,
    field: &str,
) -> anyhow::Result<Vec<Value>> {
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
        "idleDays": 7, "listed": listed, "links": links,
    }))?;
    let views = perf::compute(meta.path(), &deps, NOW)?;
    let series = views
        .pointer(&format!("/windows/24h/trends/{field}"))
        .and_then(Value::as_array)
        .context("no series")?;

    Ok(series.clone())
}

/// `(stage, mean hours, count)` of each reach series, with `listed` still in `state.json`.
fn reach(
    workspaces: &[(&str, Vec<String>)],
    listed: &[&str],
) -> anyhow::Result<Vec<(String, f64, i64)>> {
    Ok(trends(workspaces, listed, &json!({}), "reach")?
        .iter()
        .map(mean_hours("stage"))
        .collect())
}

fn mean_hours(key: &str) -> impl Fn(&Value) -> (String, f64, i64) {
    move |one| {
        let repo = one["repo"].as_str().map(|repo| format!("{repo}:"));
        (
            repo.unwrap_or_default() + one[key].as_str().unwrap_or(""),
            one["meanMs"].as_f64().unwrap_or(-1.0) / HOUR,
            one["count"].as_i64().unwrap_or(-1),
        )
    }
}

#[test]
fn a_stage_holds_its_time_until_the_next_and_a_skip_counts_as_none() -> anyhow::Result<()> {
    let workspaces = [
        (
            "a",
            vec![
                stage(6.0, "plan"),
                stage(5.0, "pr"),
                stage(3.0, "plan"),
                removed(2.0),
            ],
        ),
        (
            "b",
            vec![stage(5.0, "plan"), stage(3.0, "merged"), removed(1.0)],
        ),
        ("c", vec![stage(5.0, "unknown"), removed(1.0)]),
    ];
    let links = json!({"a": {"repos": [{"repo": "api", "prs": []}]}});

    let found = trends(&workspaces, &[], &links, "spent")?;

    assert_eq!(
        found.iter().map(mean_hours("stage")).collect::<Vec<_>>(),
        [
            row("plan", 2.0, 2),
            row("pr", 1.0, 2),
            row("api:plan", 2.0, 1),
            row("api:pr", 2.0, 1),
        ]
    );
    Ok(())
}

#[test]
fn cycle_times_are_taken_over_every_repo_and_each() -> anyhow::Result<()> {
    let pr = |opened: &str, merged: &str| json!({"state": "merged", "createdAt": opened, "mergedAt": merged});
    // Created 10 hours before now, PRs open 8 to 6 and 4 to 2 hours before it, and history starting after both
    let links = json!({"a": {"ws": "a", "created": "2025-10-08T22:53:20.000Z", "repos": [
        {"repo": "api", "prs": [pr("2025-10-09T00:53:20.000Z", "2025-10-09T02:53:20.000Z")]},
        {"repo": "web", "prs": [pr("2025-10-09T04:53:20.000Z", "2025-10-09T06:53:20.000Z")]},
    ]}});

    let found = trends(&[("a", vec![stage(1.0, "plan")])], &[], &links, "cycles")?;

    assert_eq!(
        found.iter().map(mean_hours("metric")).collect::<Vec<_>>(),
        [
            row("toPr", 2.0, 1),
            row("toMerge", 6.0, 1),
            row("total", 8.0, 1),
            row("api:toPr", 2.0, 1),
            row("api:toMerge", 2.0, 1),
            row("api:total", 4.0, 1),
            row("web:toPr", 6.0, 1),
            row("web:toMerge", 2.0, 1),
            row("web:total", 8.0, 1),
        ]
    );
    Ok(())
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
