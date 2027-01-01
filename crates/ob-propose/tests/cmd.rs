use std::path::Path;

use ob_propose::{ApplyMode, Clock, Env, Quote, reply, run};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const DIFF: &str = "--- a/README.md\n+++ b/README.md\n@@ -1 +1,2 @@\n old\n+new\n";

fn words(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn call(
    meta: &Path,
    parts: &[&str],
    apply: &dyn Fn(&Path, &str, ApplyMode) -> Option<String>,
) -> (i32, Value, String) {
    let root = |dir: &Path| Some(dir.to_path_buf());
    let read = |_: &Path| None;
    let clock = Clock {
        pid: 1,
        now_ms: &|| 0,
        pane_open: &|| Some(true),
        pause: &|_| {},
        open: &|| None,
    };
    let env = Env {
        meta,
        ws: "work",
        cwd: Path::new("/repo"),
        ws_dir: Some(Path::new("/ws/work")),
        repo_root: &root,
        apply,
        read_file: &read,
        clock: &clock,
    };
    let Some(reply) = run(&words(parts), &env) else {
        return (-1, Value::Null, "word not served".to_owned());
    };

    (
        reply.code,
        serde_json::from_str(reply.stdout.trim()).unwrap_or(Value::Null),
        reply.stderr,
    )
}

const fn fits(_: &Path, _: &str, _: ApplyMode) -> Option<String> {
    None
}

#[test]
fn add_then_status_lists_the_pending_proposal() {
    let meta = tempfile::tempdir().expect("scratch");
    let (code, added, _) = call(
        meta.path(),
        &["add", "--why", "explain", "--diff", DIFF],
        &fits,
    );

    assert_eq!(
        (code, added),
        (
            0,
            json!({"ok": true, "id": 1, "kind": "docs", "pending": 1})
        )
    );

    let (_, status, _) = call(meta.path(), &["status"], &fits);

    assert_eq!(
        status["proposals"],
        json!([{"id": 1, "status": "pending", "kind": "docs", "file": "README.md", "rev": 0}])
    );
}

#[test]
fn a_change_to_a_read_only_file_is_never_proposed() {
    use std::os::unix::fs::PermissionsExt as _;

    let meta = tempfile::tempdir().expect("scratch");
    let repo = tempfile::tempdir().expect("repo");
    let readme = repo.path().join("README.md");
    std::fs::write(&readme, "old\n").expect("readme");
    std::fs::set_permissions(&readme, std::fs::Permissions::from_mode(0o400)).expect("mode");
    // root ignores the mode, so there is nothing to see
    if std::fs::OpenOptions::new()
        .write(true)
        .open(&readme)
        .is_ok()
    {
        return;
    }
    let dir = repo.path().to_str().expect("utf-8");
    let add = ["add", "--why", "x", "--diff", DIFF, "--dir", dir];
    let (code, reply, _) = call(meta.path(), &add, &fits);

    assert_eq!(code, 1);
    assert!(
        reply["error"]
            .as_str()
            .is_some_and(|said| said.contains("read-only")),
        "{reply}"
    );
}

#[test]
fn a_diff_that_does_not_apply_is_refused() {
    let meta = tempfile::tempdir().expect("scratch");
    let (code, reply, _) = call(
        meta.path(),
        &["add", "--why", "x", "--diff", DIFF],
        &|_, _, _| Some("patch failed".to_owned()),
    );

    assert_eq!(code, 1);
    assert_eq!(reply["ok"], json!(false));
}

#[test]
fn a_kind_that_needs_no_approval_is_refused_inside_the_workspace() {
    let meta = tempfile::tempdir().expect("scratch");
    std::fs::create_dir_all(meta.path().join("agent")).expect("agent dir");
    std::fs::write(meta.path().join("agent/work.approvals"), "comments\n").expect("marker");
    let add = ["add", "--why", "x", "--diff", DIFF, "--dir", "/ws/work/app"];
    let (code, reply, _) = call(meta.path(), &add, &fits);

    assert_eq!(code, 1);
    assert_eq!(
        reply["error"],
        json!(
            "README.md: readmes changes need no approval in this workspace (agent.approvals). Make the edit directly."
        )
    );
}

#[test]
fn add_without_why_is_an_error() {
    let meta = tempfile::tempdir().expect("scratch");
    let (code, _, stderr) = call(meta.path(), &["add", "--diff", DIFF], &fits);

    assert_eq!(code, 1);
    assert!(stderr.starts_with("overbridge: --why is required"));
}

#[test]
fn an_id_is_not_used_again_after_clear() {
    let meta = tempfile::tempdir().expect("scratch");
    let add = ["add", "--why", "explain", "--diff", DIFF, "--applied"];

    call(meta.path(), &add, &fits);
    ob_propose::update_batch::<ob_propose::ModelError>(meta.path(), "work", |mut batch| {
        batch.proposals[0].status = ob_propose::Status::Approved;
        Ok(batch)
    })
    .expect("decide");

    let (cleared, _, _) = call(meta.path(), &["clear"], &fits);
    let (_, added, _) = call(meta.path(), &add, &fits);

    assert_eq!((cleared, added["id"].clone()), (0, json!(2)));
}

#[test]
fn clear_refuses_while_proposals_are_open() {
    let meta = tempfile::tempdir().expect("scratch");

    call(
        meta.path(),
        &["add", "--why", "explain", "--diff", DIFF],
        &fits,
    );

    let (code, reply, _) = call(meta.path(), &["clear"], &fits);

    assert_eq!((code, reply["ok"].clone()), (1, json!(false)));
}

#[test]
fn withdraw_removes_only_an_open_proposal_that_left_no_edit() {
    let meta = tempfile::tempdir().expect("scratch");
    let add = ["add", "--why", "explain", "--diff", DIFF];

    call(meta.path(), &add, &fits);
    call(meta.path(), &add, &fits);
    call(
        meta.path(),
        &["add", "--why", "explain", "--diff", DIFF, "--applied"],
        &fits,
    );
    ob_propose::update_batch::<ob_propose::ModelError>(meta.path(), "work", |mut batch| {
        batch.proposals[1].status = ob_propose::Status::Denied;
        Ok(batch)
    })
    .expect("decide");

    let replies: Vec<(i32, Value)> = ["1", "2", "3", "9"]
        .iter()
        .map(|id| {
            let (code, reply, _) = call(meta.path(), &["withdraw", id], &fits);

            (code, reply)
        })
        .collect();

    assert_eq!(
        replies,
        [
            (0, json!({"ok": true})),
            (
                1,
                json!({"ok": false, "error": "proposal 2 is already decided"})
            ),
            (
                1,
                json!({"ok": false, "error": "proposal 3 is already applied. Only the user can decide it"})
            ),
            (1, json!({"ok": false, "error": "there is no proposal 9"})),
        ]
    );

    let (_, status, _) = call(meta.path(), &["status"], &fits);
    let left: Vec<&Value> = status["proposals"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| &line["id"])
        .collect();

    assert_eq!(left, [&json!(2), &json!(3)]);
}

#[test]
fn a_reply_is_proposed_with_its_reason_and_never_without_one() {
    let meta = tempfile::tempdir().expect("scratch");
    let quote = |_: &str| {
        Ok(Quote {
            holds: false,
            place: "o/r#1 a.rs:3".to_owned(),
            comments: vec![("bob".to_owned(), "why?".to_owned())],
        })
    };
    let unexplained = reply(meta.path(), "work", &words(&["T1", "--body", "ok"]), &quote);
    let proposed = reply(
        meta.path(),
        "work",
        &words(&["T1", "--body", "ok", "--why", "answers"]),
        &quote,
    );

    assert_eq!((unexplained.code, proposed.code), (1, 0));
    assert_eq!(
        call(meta.path(), &["status"], &fits).1["proposals"],
        json!([{"id": 1, "status": "pending", "kind": "reply", "file": "o/r#1 a.rs:3", "rev": 0}])
    );
}
