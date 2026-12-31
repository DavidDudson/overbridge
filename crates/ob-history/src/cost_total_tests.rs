use std::collections::BTreeMap;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{Lost, Pricing, armada_workspaces, report, totals};
use crate::ci_cost::CiSpent;
use crate::summary::Summary;

fn history(turns: f64, usd: f64, priced: f64) -> Summary {
    let mut found = Summary {
        turns,
        model_ms: 40_000.0,
        tool_ms: 20_000.0,
        blocked_ms: 900_000.0,
        idle_ms: 900_000.0,
        ..Summary::default()
    };
    found.cost.usd = usd;
    found.cost.priced = priced;
    found
}

fn ci(usd: Option<f64>, not_priced: u64) -> CiSpent {
    CiSpent {
        usd,
        ms: 240_000,
        not_priced,
    }
}

fn folded(rows: &[(&str, Summary)], jobs: &[(&str, CiSpent)]) -> Value {
    let rows: Vec<(String, Summary)> = rows
        .iter()
        .map(|(ws, found)| ((*ws).to_owned(), found.clone()))
        .collect();
    let jobs: BTreeMap<String, CiSpent> = jobs
        .iter()
        .map(|(ws, found)| ((*ws).to_owned(), *found))
        .collect();

    report(&rows, &jobs, &Lost::default()).to_json()
}

#[test]
fn both_parts_add_up_and_waiting_is_left_out() {
    let got = folded(
        &[("a", history(1.0, 1.2, 1.0))],
        &[("a", ci(Some(0.048), 0))],
    );

    assert_eq!(
        got["total"],
        json!({
            "cost": {"ciUsd": 0.048, "tokenUsd": 1.2, "usd": 1.248, "partial": false},
            "time": {"ciMs": 240_000, "agentMs": 60_000, "ms": 300_000, "partial": false},
        })
    );
}

#[rstest::rstest]
#[case::no_ci(Some(1.0), None, json!({"ciUsd": null, "tokenUsd": 0.5, "usd": 0.5, "partial": true}))]
#[case::unpriced_runner(Some(1.0), Some(ci(None, 1)),
    json!({"ciUsd": null, "tokenUsd": 0.5, "usd": 0.5, "partial": true}))]
#[case::some_jobs_unpriced(Some(1.0), Some(ci(Some(0.25), 1)),
    json!({"ciUsd": 0.25, "tokenUsd": 0.5, "usd": 0.75, "partial": true}))]
#[case::unpriced_model(Some(0.0), Some(ci(Some(0.25), 0)),
    json!({"ciUsd": 0.25, "tokenUsd": null, "usd": 0.25, "partial": true}))]
fn a_missing_part_is_absent_and_marks_the_total(
    #[case] priced: Option<f64>,
    #[case] jobs: Option<CiSpent>,
    #[case] want: Value,
) {
    let found = history(1.0, 0.5, priced.unwrap_or_default());
    let jobs: Vec<(&str, CiSpent)> = jobs.into_iter().map(|jobs| ("a", jobs)).collect();
    let got = folded(&[("a", found)], &jobs);

    assert_eq!(got["total"]["cost"], want);
}

#[test]
fn a_gap_in_one_workspace_marks_the_sum_and_reads_not_recorded() {
    let rows = [("a", history(1.0, 1.0, 1.0)), ("b", history(1.0, 2.0, 1.0))];
    let jobs = BTreeMap::from([("a".to_owned(), ci(Some(0.25), 0))]);
    let rows: Vec<(String, Summary)> = rows
        .into_iter()
        .map(|(ws, found)| (ws.to_owned(), found))
        .collect();
    let report = report(&rows, &jobs, &Lost::default());

    assert_eq!(report.to_json()["total"]["cost"]["partial"], true);
    assert_eq!(
        report.lines()[3]
            .split("  ")
            .map(str::trim)
            .filter(|cell| !cell.is_empty())
            .collect::<Vec<_>>(),
        [
            "b",
            "not recorded",
            "$2.000",
            "$2.000*",
            "not recorded",
            "1m00s",
            "1m00s*"
        ]
    );
}

#[test]
fn a_recorded_part_without_a_price_reads_not_priced() {
    let mut found = history(1.0, 0.0, 0.0);
    found.cost.unpriced = 1.0;
    let rows = [("a".to_owned(), found)];
    let jobs = BTreeMap::from([("a".to_owned(), ci(None, 1))]);

    let lines = report(&rows, &jobs, &Lost::default()).lines();

    assert_eq!(lines[3].matches("not priced").count(), 3);
}

#[rstest::rstest]
#[case::live("night", &["a"])]
#[case::forgotten_items("loop", &["a", "gone"])]
#[case::latest_closed("done", &["new"])]
fn an_armada_names_its_workspaces(#[case] name: &str, #[case] want: &[&str]) {
    let meta = tempfile::tempdir().unwrap();
    let dir = meta.path().join("armada");
    std::fs::create_dir_all(dir.join("closed")).unwrap();
    let record = |ws: &str| json!({"items": [{"workspace": ws}, {}]}).to_string();
    let used = json!({"workspaces": ["gone", "a"], "items": [{"workspace": "a"}]}).to_string();
    std::fs::write(dir.join("loop.json"), used).unwrap();
    std::fs::write(dir.join("night.json"), record("a")).unwrap();
    std::fs::write(dir.join("closed/done.5.json"), record("old")).unwrap();
    std::fs::write(dir.join("closed/done.12.json"), record("new")).unwrap();

    let got = armada_workspaces(meta.path(), name).unwrap();

    assert_eq!(got.iter().map(String::as_str).collect::<Vec<_>>(), want);
    armada_workspaces(meta.path(), "never").unwrap_err();
}

/// History lines at 100 and 200, a CI job of `gone` ending at 100 and one of `a` at 200, the older half of each log cut.
fn cut_logs() -> tempfile::TempDir {
    let meta = tempfile::tempdir().unwrap();
    let log = |dir: &str, name: &str, lines: &str| {
        std::fs::create_dir_all(meta.path().join(dir)).unwrap();
        let file = meta.path().join(dir).join(name);
        std::fs::write(&file, lines).unwrap();
        ob_fs::cut_to_newest_half(&file).unwrap();
    };
    log(
        "history",
        "a.jsonl",
        "{\"at\":100}\n{\"at\":150}\n{\"at\":200}\n{\"at\":250}\n",
    );
    log(
        "ci-jobs",
        "jobs.jsonl",
        "{\"ws\":\"gone\",\"endedMs\":100}\n{\"ws\":\"a\",\"endedMs\":200}\n",
    );
    meta
}

#[test]
fn an_empty_report_says_when_records_were_cut() {
    let meta = cut_logs();
    let lost = Lost::find(meta.path(), [], 50.0, |_| true);

    let got = report(&[], &BTreeMap::new(), &lost).lines();

    assert_eq!(
        got,
        ["nothing left for this selection: records inside the window were trimmed"]
    );
}

#[rstest::rstest]
#[case::history_lost(&[200.0, 250.0], 50.0, "a", true, false)]
#[case::server_store_still_holds_it(&[100.0, 150.0, 200.0], 50.0, "a", false, false)]
#[case::server_missed_the_newer_dropped_lines(&[100.0, 200.0], 50.0, "a", true, false)]
#[case::nothing_read(&[], 50.0, "a", true, false)]
#[case::cut_before_the_window(&[200.0], 160.0, "a", false, false)]
#[case::jobs_lost(&[100.0, 150.0], 50.0, "gone", false, true)]
fn a_log_cut_inside_the_window_marks_the_total(
    #[case] times: &[f64],
    #[case] since: f64,
    #[case] ws: &str,
    #[case] history_cut: bool,
    #[case] jobs_cut: bool,
) {
    let meta = cut_logs();
    let lost = Lost::find(meta.path(), [("a", times.to_vec())], since, |found| {
        found == ws
    });
    // `a` has both parts, so only a cut can mark the total
    let rows = [("a".to_owned(), history(1.0, 1.0, 1.0))];
    let jobs = BTreeMap::from([("a".to_owned(), ci(Some(0.25), 0))]);
    let got = report(&rows, &jobs, &lost).to_json();

    assert_eq!(got["total"]["cost"]["partial"], history_cut || jobs_cut);
    assert_eq!(got["total"]["time"]["partial"], history_cut || jobs_cut);
}

#[test]
fn the_totals_read_from_disk_hold_only_the_named_workspaces() {
    let meta = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(meta.path().join("ci-jobs")).unwrap();
    let job = |ws: &str| {
        json!({"ws": ws, "run": 1, "workflow": "CI", "name": "test", "labels": ["big-box"],
               "startedMs": 1_000, "endedMs": 61_000, "result": "success"})
        .to_string()
    };
    let jobs = format!("{}\n{}\n", job("a"), job("b"));
    std::fs::write(meta.path().join("ci-jobs/jobs.jsonl"), jobs).unwrap();
    let pricing =
        Pricing::of(&json!({"runnerRates": {"big-box": {"usdPerMinute": 0.5, "vcpus": 16}}}));
    let names = ["a".to_owned()].into();

    let got = totals(meta.path(), &pricing, 0.0, Some(&names)).unwrap();

    assert_eq!(
        got.rows
            .iter()
            .map(|(ws, _)| ws.as_str())
            .collect::<Vec<_>>(),
        ["a"]
    );
    assert_eq!(
        (
            got.total.ci_usd,
            got.total.token_usd,
            got.total.cost_partial
        ),
        (Some(0.5), None, true)
    );
}
