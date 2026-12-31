use std::collections::BTreeMap;
use std::path::Path;

use ob_job::ci::read;
use ob_proto::state::State;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{Answer, refresh};

const HOUR: u64 = 3_600_000;
/// 2026-01-02T00:00:00Z
const NOW: u64 = 1_767_312_000_000;

fn state(workspaces: &Value) -> State {
    serde_json::from_value(json!({ "version": 1, "workspaces": workspaces })).unwrap()
}

fn owning() -> State {
    state(&json!({
        "w1": { "created": "2026-01-01T00:00:00Z", "repos": { "app": { "branch": "12-x", "pr": 14 } } },
        "r1": { "review": { "slug": "o/app", "pr": 3, "status": "ready", "since": "2026-01-01T00:00:00Z" }, "repos": { "app": { "branch": "theirs" } } },
    }))
}

fn run(id: u64, attempt: u64, head: &str, created: &str) -> Value {
    json!({
        "id": id, "run_attempt": attempt, "name": "CI", "status": "completed",
        "created_at": created, "head_repository": { "full_name": head },
    })
}

fn job(id: u64, attempt: u64, result: &str, minute: u8) -> Value {
    json!({
        "id": id, "run_attempt": attempt, "name": "test", "labels": ["ubuntu-latest"],
        "conclusion": result,
        "started_at": format!("2026-01-01T01:{minute:02}:00Z"),
        "completed_at": format!("2026-01-01T01:{minute:02}:30Z"),
    })
}

/// Answers each run list with `runs` and each job list with `jobs`, noting the paths asked.
fn pass(
    meta: &Path,
    now: u64,
    state: &State,
    (runs, jobs): (Vec<Value>, Vec<Value>),
) -> Vec<String> {
    let slugs = BTreeMap::from([("app".to_owned(), Some("o/app".to_owned()))]);
    let mut asked = Vec::new();

    refresh(meta, now, state, &slugs, |path, etag| {
        asked.push(format!("{path} {}", etag.unwrap_or("-")));
        let body = if path.contains("/jobs?") {
            json!({ "jobs": jobs })
        } else {
            json!({ "workflow_runs": runs })
        };

        Some(Answer {
            status: 200,
            etag: Some("tag".to_owned()),
            body: body.to_string(),
        })
    });

    asked
}

fn kept(meta: &Path) -> Vec<(u64, u64, Option<u64>, String, String)> {
    read(meta)
        .into_iter()
        .map(|job| (job.job, job.attempt, job.pr, job.ws, job.result))
        .collect()
}

#[test]
fn only_owned_runs_are_read_and_a_rerun_adds_its_attempt() {
    let meta = tempfile::tempdir().unwrap();
    let ours = |attempt| run(9, attempt, "o/app", "2026-01-01T01:00:00Z");
    let others = [
        run(7, 1, "fork/app", "2026-01-01T01:00:00Z"),
        run(8, 1, "o/app", "2025-12-31T23:00:00Z"),
    ];
    let list: Vec<Value> = others.iter().cloned().chain([ours(1)]).collect();

    let first = pass(
        meta.path(),
        NOW,
        &owning(),
        (list, vec![job(1, 1, "cancelled", 0)]),
    );
    let soon = pass(meta.path(), NOW + 1, &owning(), (Vec::new(), Vec::new()));
    let again = pass(
        meta.path(),
        NOW + HOUR,
        &owning(),
        (
            vec![ours(2)],
            vec![job(1, 1, "cancelled", 0), job(2, 2, "success", 5)],
        ),
    );

    assert_eq!(
        first,
        [
            "/repos/o/app/actions/runs?branch=12-x&per_page=100 -",
            "/repos/o/app/actions/runs/9/jobs?filter=all&per_page=100&page=1 -",
        ]
    );
    assert_eq!(soon, Vec::<String>::new());
    assert_eq!(
        again[0],
        "/repos/o/app/actions/runs?branch=12-x&per_page=100 tag"
    );
    assert_eq!(
        kept(meta.path()),
        [
            (1, 1, Some(14), "w1".to_owned(), "cancelled".to_owned()),
            (2, 2, Some(14), "w1".to_owned(), "success".to_owned()),
        ]
    );
}

#[test]
fn a_removed_workspaces_runs_are_read_for_a_day() {
    let meta = tempfile::tempdir().unwrap();
    let gone = state(&json!({}));
    pass(meta.path(), NOW, &owning(), (Vec::new(), Vec::new()));

    pass(
        meta.path(),
        NOW + HOUR,
        &gone,
        (
            vec![
                run(9, 1, "o/app", "2026-01-01T01:00:00Z"),
                // started after the claim went
                run(10, 1, "o/app", "2026-01-02T02:00:00Z"),
            ],
            vec![job(1, 1, "success", 0)],
        ),
    );
    let later = pass(
        meta.path(),
        NOW + 26 * HOUR,
        &gone,
        (Vec::new(), Vec::new()),
    );

    assert_eq!(
        kept(meta.path()),
        [(1, 1, Some(14), "w1".to_owned(), "success".to_owned())]
    );
    assert_eq!(later, Vec::<String>::new());
}
