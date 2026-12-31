use std::collections::BTreeMap;
use std::path::Path;

use ob_job::ci::read;
use ob_proto::state::State;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::{Answer, Claims, EVERY_MS, refresh};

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
        "repository": { "private": false },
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

fn stacked(_: &str, branch: &str) -> Vec<String> {
    if branch == "12-x" {
        vec!["12-base".to_owned(), "12-x".to_owned()]
    } else {
        Vec::new()
    }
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

    let claims = Claims {
        state,
        slugs: &slugs,
        layers: stacked,
    };
    refresh(meta, now, &claims, |path, etag| {
        asked.push(format!("{path} {}", etag.unwrap_or("-")));
        let body = if path.contains("/jobs?") {
            json!({ "jobs": jobs })
        } else if path.contains("branch=12-x&") {
            json!({ "workflow_runs": runs })
        } else {
            json!({ "workflow_runs": [] })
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
    let ours = |attempt| run(9, attempt, "o/app", "2026-01-02T00:30:00Z");
    let others = [
        run(7, 1, "fork/app", "2026-01-02T00:30:00Z"),
        run(8, 1, "o/app", "2026-01-01T23:00:00Z"),
    ];
    let list: Vec<Value> = others.iter().cloned().chain([ours(1)]).collect();

    let seen = pass(meta.path(), NOW, &owning(), (Vec::new(), Vec::new()));
    let first = pass(
        meta.path(),
        NOW + HOUR,
        &owning(),
        (list, vec![job(1, 1, "cancelled", 0)]),
    );
    let soon = pass(
        meta.path(),
        NOW + HOUR + 1,
        &owning(),
        (Vec::new(), Vec::new()),
    );
    let again = pass(
        meta.path(),
        NOW + 2 * HOUR,
        &owning(),
        (
            vec![ours(2)],
            vec![job(1, 1, "cancelled", 0), job(2, 2, "success", 5)],
        ),
    );

    assert_eq!(
        seen,
        [
            "/repos/o/app/actions/runs?branch=12-base&per_page=100 -",
            "/repos/o/app/actions/runs?branch=12-x&per_page=100 -",
        ]
    );
    assert_eq!(read(meta.path())[0].private, Some(false));
    assert_eq!(
        first[1..],
        [
            "/repos/o/app/actions/runs?branch=12-x&per_page=100 tag",
            "/repos/o/app/actions/runs/9/jobs?filter=all&per_page=100&page=1 -",
        ]
    );
    assert_eq!(soon, Vec::<String>::new());
    assert_eq!(
        again[0],
        "/repos/o/app/actions/runs?branch=12-base&per_page=100 tag"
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
        NOW + 3 * HOUR,
        &gone,
        (
            vec![
                run(9, 1, "o/app", "2026-01-02T00:30:00Z"),
                // started after the claim went
                run(10, 1, "o/app", "2026-01-02T04:00:00Z"),
            ],
            vec![job(1, 1, "success", 0)],
        ),
    );
    let later = pass(
        meta.path(),
        NOW + 28 * HOUR,
        &gone,
        (Vec::new(), Vec::new()),
    );

    assert_eq!(
        kept(meta.path()),
        [(1, 1, Some(14), "w1".to_owned(), "success".to_owned())]
    );
    assert_eq!(later, Vec::<String>::new());
}

#[test]
fn a_run_from_before_the_claim_or_while_it_was_gone_is_not_recorded() {
    let meta = tempfile::tempdir().unwrap();
    let gone = state(&json!({}));
    pass(meta.path(), NOW, &owning(), (Vec::new(), Vec::new()));
    pass(meta.path(), NOW + HOUR, &gone, (Vec::new(), Vec::new()));
    pass(
        meta.path(),
        NOW + 3 * HOUR,
        &owning(),
        (Vec::new(), Vec::new()),
    );

    pass(
        meta.path(),
        NOW + 4 * HOUR,
        &owning(),
        (
            vec![
                // before the claim was first seen, after the workspace was made
                run(8, 1, "o/app", "2026-01-01T23:00:00Z"),
                run(10, 1, "o/app", "2026-01-02T02:00:00Z"),
            ],
            vec![job(1, 1, "success", 0)],
        ),
    );

    assert_eq!(kept(meta.path()), []);
}

#[test]
fn a_branch_whose_read_fails_goes_last_next_pass() {
    let meta = tempfile::tempdir().unwrap();
    let slugs = BTreeMap::from([("app".to_owned(), Some("o/app".to_owned()))]);
    let mut first = Vec::new();
    let claims = Claims {
        state: &owning(),
        slugs: &slugs,
        layers: stacked,
    };
    refresh(meta.path(), NOW, &claims, |path, _| {
        first.push(path.to_owned());

        None
    });

    let next = pass(
        meta.path(),
        NOW + EVERY_MS,
        &owning(),
        (Vec::new(), Vec::new()),
    );

    assert_eq!(
        first,
        ["/repos/o/app/actions/runs?branch=12-base&per_page=100"]
    );
    assert_eq!(
        next[0],
        "/repos/o/app/actions/runs?branch=12-x&per_page=100 -"
    );
}
