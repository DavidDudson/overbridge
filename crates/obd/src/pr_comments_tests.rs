use ob_fs::inbox::read;
use ob_proto::state::CommentOutcome;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::*;

const NOW: u64 = 1_798_588_800_000;

fn state() -> State {
    let entry = |pr: u64, ws: &str| {
        json!({"repo": "app", "slug": "acme/app", "branch": "b", "pr": pr, "ws": ws,
               "since": "2026-12-30T00:00:00.000Z", "noticedAt": "2026-12-30T00:00:00.000Z"})
    };
    serde_json::from_value(json!({
        "version": 1,
        "workspaces": {"low": {"repos": {}}, "top": {"repos": {}}},
        "watching": {"acme/app#1": entry(1, "low"), "acme/app#2": entry(2, "top")},
    }))
    .unwrap()
}

fn rows(updated: &str) -> Vec<PrFacts> {
    [1, 2]
        .map(|number| PrFacts {
            repo: "acme/app".into(),
            number,
            updated_at: Some(updated.into()),
            ..PrFacts::default()
        })
        .to_vec()
}

fn pull(id: &str) -> Value {
    json!({"pullRequest": {"comments": {"nodes": [{
        "id": id, "url": "https://g/x", "body": "please fix", "publishedAt": "2027-01-01T00:00:00Z",
        "viewerDidAuthor": false, "author": {"__typename": "Bot", "login": "rabbit"},
    }]}}})
}

fn reply() -> String {
    json!({"data": {"p0": pull("a"), "p1": pull("b")}}).to_string()
}

fn ids(meta: &Path, ws: &str) -> Vec<String> {
    read(meta, ws).into_iter().map(|event| event.id).collect()
}

#[test]
fn each_layer_gets_its_comment_once_even_when_the_pr_moves_again() {
    let meta = tempfile::tempdir().unwrap();
    let state = state();

    for updated in ["2027-01-01T00:00:00Z", "2027-01-02T00:00:00Z"] {
        run(meta.path(), NOW, &state, (&rows(updated), true), |_| {
            reply()
        });
    }

    assert_eq!(ids(meta.path(), "low"), ["comment:a"]);
    assert_eq!(ids(meta.path(), "top"), ["comment:b"]);
}

#[test]
fn comments_from_before_the_watched_turn_are_not_delivered() {
    let meta = tempfile::tempdir().unwrap();
    let mut state = state();
    for entry in state.watching.iter_mut().flat_map(|all| all.values_mut()) {
        entry.turn_started_at = Some("2027-01-02T00:00:00.000Z".into());
    }

    run(
        meta.path(),
        NOW,
        &state,
        (&rows("2027-01-03T00:00:00Z"), true),
        |_| reply(),
    );

    assert_eq!(ids(meta.path(), "low"), [""; 0]);
}

#[test]
fn a_removed_workspace_finds_its_comment_in_the_inbox() {
    let meta = tempfile::tempdir().unwrap();
    let mut state = state();
    state.workspaces.clear();

    run(
        meta.path(),
        NOW,
        &state,
        (&rows("2027-01-01T00:00:00Z"), true),
        |_| reply(),
    );

    assert_eq!(ids(meta.path(), "low"), ["comment:a"]);
}

#[test]
fn comments_wait_for_the_workspace_and_then_share_one_triage_task() {
    let meta = tempfile::tempdir().unwrap();
    let file = meta.path().join("state.json");
    let tasks = || -> Vec<(String, Vec<String>)> {
        let held: State = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        ob_inbox::tasks_of(&serde_json::to_value(&held.workspaces["low"]).unwrap())
            .unwrap()
            .into_iter()
            .map(|task| {
                let comments = task.comments.into_iter().map(|one| one.id).collect();
                (task.source.unwrap(), comments)
            })
            .collect()
    };
    let rows = rows("2027-01-01T00:00:00Z");
    let mut away = state();
    away.workspaces.clear();
    std::fs::write(&file, serde_json::to_vec(&away).unwrap()).unwrap();

    run(meta.path(), NOW, &away, (&rows, true), |_| reply());
    std::fs::write(&file, serde_json::to_vec(&state()).unwrap()).unwrap();
    run(meta.path(), NOW, &state(), (&rows, true), |_| reply());

    assert_eq!(
        tasks(),
        [("review:acme/app#1".to_owned(), vec!["a".to_owned()])]
    );
}

#[test]
fn a_revived_workspace_gets_its_outcomes_back() {
    let meta = tempfile::tempdir().unwrap();
    let file = meta.path().join("state.json");
    let fresh = serde_json::to_vec(&state()).unwrap();
    let rows = rows("2027-01-01T00:00:00Z");
    let pass = || {
        run(meta.path(), NOW, &state(), (&rows, true), |_| reply());
    };
    std::fs::write(&file, &fresh).unwrap();

    pass();
    let declined = CommentOutcome::Declined {
        reason: "intended".into(),
    };
    ob_inbox::change_tasks(meta.path(), "low", &SystemPace, 0, |tasks| {
        tasks[0].comments[0].outcome = Some(declined.clone());

        Ok(())
    })
    .unwrap();
    pass();
    std::fs::write(&file, &fresh).unwrap();
    pass();

    let held: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let tasks = ob_inbox::tasks_of(&held["workspaces"]["low"]).unwrap();
    let got: Vec<_> = tasks
        .iter()
        .flat_map(|task| {
            let done = task.resolution.is_some();
            task.comments
                .iter()
                .map(move |one| (one.outcome.clone(), done))
        })
        .collect();
    assert_eq!(got, [(Some(declined), true)]);
}

#[test]
fn a_pr_that_did_not_move_is_not_read_and_a_failed_read_is_asked_again() {
    let meta = tempfile::tempdir().unwrap();
    let state = state();
    let rows = rows("2027-01-01T00:00:00Z");
    let mut reads = 0;

    for answer in [String::new(), reply(), reply()] {
        run(meta.path(), NOW, &state, (&rows, true), |_| {
            reads += 1;
            answer
        });
    }

    assert_eq!((reads, ids(meta.path(), "low").len()), (2, 1));
}
