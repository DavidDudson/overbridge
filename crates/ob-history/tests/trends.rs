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

/// A turn ending `ago` before now.
fn turn(ago: f64) -> [String; 2] {
    [("UserPromptSubmit", ago + 1.0), ("Stop", ago)].map(|(event, ago)| {
        json!({"at": NOW - ago, "kind": "claude", "event": event, "session": "s"}).to_string()
    })
}

/// The `window` trends over these workspaces' history, with `listed` still in `state.json`.
fn trends(
    window: &str,
    workspaces: &[(&str, Vec<String>)],
    live: &[&str],
) -> anyhow::Result<Value> {
    linked(window, workspaces, live, &json!({}))
}

fn linked(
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

/// `(per, repo, mean, count)` of each turns series.
fn turn_totals(trends: &Value) -> Vec<(String, String, f64, i64)> {
    trends["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|series| {
            (
                series["per"].as_str().unwrap_or("").to_owned(),
                series["repo"].as_str().unwrap_or("").to_owned(),
                series["mean"].as_f64().unwrap_or(-1.0),
                series["count"].as_i64().unwrap_or(-1),
            )
        })
        .collect()
}

fn turned(per: &str, repo: &str, mean: f64, count: i64) -> (String, String, f64, i64) {
    (per.to_owned(), repo.to_owned(), mean, count)
}

/// Three turns before the first PR opens, one after the second.
fn four_turns() -> Vec<String> {
    [5.0, 4.0, 3.0, 1.0]
        .into_iter()
        .flat_map(|hours| turn(hours * HOUR))
        .collect()
}

#[test]
fn a_merged_pr_counts_the_turns_its_pr_row_does() -> anyhow::Result<()> {
    let links = json!({"a": {"ws": "a", "repos": [{"repo": "app", "prs": [
        {"number": 1, "state": "merged", "createdAt": "2025-10-09T06:00:00.000Z", "mergedAt": "2025-10-09T07:00:00.000Z"},
        {"number": 2, "state": "merged", "createdAt": "2025-10-09T06:30:00.000Z", "mergedAt": "2025-10-09T08:30:00.000Z"},
        {"number": 3, "state": "open", "createdAt": "2025-10-09T08:40:00.000Z"},
    ]}]}});

    let got = linked("24h", &[("a", four_turns())], &["a"], &links)?;

    assert_eq!(
        turn_totals(&got),
        [turned("pr", "", 2.0, 2), turned("pr", "app", 2.0, 2)]
    );
    Ok(())
}

#[test]
fn a_pr_two_workspaces_link_is_one_pr() -> anyhow::Result<()> {
    let pr = json!({"repo": "app", "prs": [
        {"number": 1, "state": "merged", "createdAt": "2025-10-09T06:00:00.000Z", "mergedAt": "2025-10-09T07:00:00.000Z"},
    ]});
    let links = json!({"a": {"ws": "a", "repos": [pr]}, "b": {"ws": "b", "repos": [pr]}});

    let got = linked(
        "24h",
        &[("a", four_turns()), ("b", four_turns())],
        &["a", "b"],
        &links,
    )?;

    assert_eq!(
        turn_totals(&got),
        [turned("pr", "", 8.0, 1), turned("pr", "app", 8.0, 1)]
    );
    Ok(())
}

#[rstest]
#[case::ended_with_no_pr(&[], &[turned("workspace", "", 4.0, 1)])]
#[case::still_live(&["a"], &[])]
fn every_turn_counts_for_an_ended_workspace(
    #[case] live: &[&str],
    #[case] expected: &[(String, String, f64, i64)],
) -> anyhow::Result<()> {
    let got = trends("24h", &[("a", four_turns())], live)?;

    assert_eq!(turn_totals(&got), expected);
    Ok(())
}
