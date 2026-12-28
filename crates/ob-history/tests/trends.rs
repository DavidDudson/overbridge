//! The trends view over history files: which workspaces count, where, and from when.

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
const DAY: f64 = 86_400_000.0;

/// A check ending `ago` before now.
fn check(ago: f64, repo: &str, run: u32, queued: u32) -> String {
    json!({
        "at": NOW - ago, "kind": "check", "repo": repo, "command": "cargo test", "cls": "test",
        "queuedMs": queued, "runMs": run, "exit": 0,
    })
    .to_string()
}

/// The `window` trends over these workspaces' checks, with `listed` still in `state.json`.
fn trends(
    window: &str,
    workspaces: &[(&str, Vec<String>)],
    live: &[&str],
) -> anyhow::Result<Value> {
    views(workspaces, live, &json!({}))?
        .pointer(&format!("/windows/{window}/trends"))
        .cloned()
        .context("no trends")
}

/// Every perf view over these workspaces and the PRs they link.
fn views(
    workspaces: &[(&str, Vec<String>)],
    live: &[&str],
    links: &Value,
) -> anyhow::Result<Value> {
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
        "idleDays": 7, "listed": live, "links": links,
    }))?;

    Ok(perf::compute(meta.path(), &deps, NOW)?)
}

/// `(repo, metric, mean, count)` of each series.
fn totals(trends: &Value) -> Vec<(String, String, i64, i64)> {
    let text = |series: &Value, key: &str| {
        series
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let number = |series: &Value, key: &str| series.get(key).and_then(Value::as_i64).unwrap_or(-1);

    trends
        .get("series")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|series| {
            (
                text(series, "repo"),
                text(series, "metric"),
                number(series, "meanMs"),
                number(series, "count"),
            )
        })
        .collect()
}

fn row(repo: &str, metric: &str, mean: i64, count: i64) -> (String, String, i64, i64) {
    (repo.to_owned(), metric.to_owned(), mean, count)
}

#[test]
fn a_workspace_counts_once_with_its_total_in_the_bucket_it_ended() -> anyhow::Result<()> {
    let got = trends(
        "7d",
        &[
            (
                "a",
                vec![check(3.0 * DAY, "app", 100, 10), check(DAY, "lib", 300, 30)],
            ),
            ("b", vec![check(DAY, "app", 200, 0)]),
        ],
        &[],
    )?;
    let filled: Vec<i64> = got["series"][0]["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|bucket| bucket["count"].as_i64())
        .filter(|count| *count > 0)
        .collect();

    assert_eq!(filled, [2]);
    assert_eq!(
        totals(&got),
        [
            row("", "run", 300, 2),
            row("", "queue", 20, 2),
            row("app", "run", 150, 2),
            row("app", "queue", 5, 2),
            row("lib", "run", 300, 1),
            row("lib", "queue", 30, 1),
        ]
    );
    Ok(())
}

#[rstest]
#[case::a_live_workspace_has_not_ended("24h", &["a"], &[])]
#[case::one_that_ended_before_the_window("1h", &[], &[])]
#[case::a_removed_one_counts("24h", &[], &[row("", "run", 100, 1), row("", "queue", 0, 1), row("app", "run", 100, 1), row("app", "queue", 0, 1)])]
fn counts_only_workspaces_that_ended_in_the_window(
    #[case] window: &str,
    #[case] live: &[&str],
    #[case] expected: &[(String, String, i64, i64)],
) -> anyhow::Result<()> {
    let got = trends(
        window,
        &[("a", vec![check(2.0 * HOUR, "app", 100, 0)])],
        live,
    )?;

    assert_eq!(totals(&got), expected);
    Ok(())
}

#[rstest]
#[case::the_window_reaches_further_back("7d", Some("2025-10-07"))]
#[case::the_window_is_covered("24h", None)]
#[case::all_time_always_says("all", Some("2025-10-07"))]
fn says_where_history_starts(
    #[case] window: &str,
    #[case] start: Option<&str>,
) -> anyhow::Result<()> {
    let got = trends(window, &[("a", vec![check(2.0 * DAY, "app", 1, 0)])], &[])?;

    assert_eq!(got["historyStart"].as_str(), start);
    Ok(())
}

/// A stage recorded `ago` before now.
fn stage(ago: f64, stage: &str) -> String {
    json!({"at": NOW - ago, "kind": "stage", "stage": stage}).to_string()
}

/// `(per, repo, mean, count, by kind in the newest bucket)` of each loop series.
fn loop_totals(trends: &Value) -> Vec<Value> {
    trends["loops"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|series| {
            let newest = series["buckets"].as_array().and_then(|all| all.last());
            json!([
                series["per"],
                series["repo"],
                series["mean"],
                series["count"],
                newest.map(|bucket| &bucket["byKind"]),
            ])
        })
        .collect()
}

#[test]
fn averages_the_loops_of_each_finished_workspace_by_kind() -> anyhow::Result<()> {
    let got = trends(
        "24h",
        &[
            (
                "a",
                vec![
                    stage(1000.0 * 90.0, "ci-fix"),
                    stage(1000.0 * 80.0, "ci"),
                    stage(1000.0 * 40.0, "ci-fix"),
                    stage(1000.0 * 10.0, "review-fix"),
                ],
            ),
            ("b", vec![stage(HOUR / 100.0, "plan")]),
            ("never-staged", vec![check(HOUR / 100.0, "app", 1, 0)]),
            ("live", vec![stage(HOUR / 100.0, "ci-fix")]),
        ],
        &["live"],
    )?;

    assert_eq!(
        loop_totals(&got),
        [json!(["workspace", null, 1.5, 2, [0, 0.5, 1, 0, 0]])]
    );
    Ok(())
}

/// A workspace's links to one PR of `o/app`, merged within the last day.
fn linked(number: u32) -> Value {
    json!({"repos": [{"repo": "app", "slug": "o/app", "prs": [{
        "number": number, "state": "MERGED",
        "createdAt": "2025-10-09T00:00:00Z", "mergedAt": "2025-10-09T08:00:00Z",
    }]}]})
}

#[test]
fn averages_each_merged_pr_once_and_totals_its_row() -> anyhow::Result<()> {
    let got = views(
        &[
            (
                "a",
                vec![
                    stage(3.0 * HOUR, "ci-fix"),
                    stage(2.0 * HOUR, "ci"),
                    stage(HOUR, "ci-fix"),
                ],
            ),
            ("review", vec![stage(HOUR, "plan")]),
            ("b", vec![stage(HOUR, "plan")]),
        ],
        &["a", "review", "b"],
        &json!({"a": linked(7), "review": linked(7), "b": linked(8)}),
    )?;
    let rows: Vec<Value> = got["windows"]["24h"]["prs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| json!([row["ws"], row["loops"]]))
        .collect();

    assert_eq!(
        loop_totals(&got["windows"]["24h"]["trends"]),
        [
            json!(["pr", null, 1, 2, [0, 0, 1, 0, 0]]),
            json!(["pr", "app", 1, 2, [0, 0, 1, 0, 0]]),
        ]
    );
    assert!(rows.contains(&json!(["a", 2])), "{rows:?}");
    Ok(())
}
