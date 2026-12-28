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
    trends_with(window, workspaces, live, &json!({}))
}

/// [`trends`] with these workspaces' PR links.
fn trends_with(
    window: &str,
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

    let views = perf::compute(meta.path(), &deps, NOW)?;

    views
        .pointer(&format!("/windows/{window}/trends"))
        .cloned()
        .context("no trends")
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

#[test]
fn a_pr_linked_from_two_workspaces_counts_once_with_their_runs_summed() -> anyhow::Result<()> {
    let links = json!({"repos": [{"repo": "app", "slug": "o/app", "prs": [
        {"number": 1, "state": "merged", "mergedAt": "2025-10-08T12:00:00.000Z"}]}]});
    let runs = vec![check(2.0 * DAY, "app", 1, 0), check(2.0 * DAY, "app", 1, 0)];
    let got = trends_with(
        "7d",
        &[
            ("a", runs),
            ("b", vec![check(DAY, "app", 1, 0)]),
            ("review-app-1", vec![check(DAY, "app", 1, 0)]),
        ],
        &[],
        &json!({"a": links, "b": links, "review-app-1": links}),
    )?;

    assert_eq!(
        (
            &got["prs"][0]["metric"],
            &got["prs"][0]["mean"],
            &got["prs"][0]["count"]
        ),
        (&json!("runs"), &json!(3), &json!(1))
    );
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
