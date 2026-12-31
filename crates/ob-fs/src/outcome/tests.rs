use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use pretty_assertions::assert_eq;

use super::*;

fn ran(result: CheckResult, run_ms: u64) -> CheckCall {
    CheckCall::Ran { result, run_ms }
}

fn claim(meta: &Path, branch: &str) {
    let state = serde_json::json!({"workspaces": {"w": {"repos": {"app": {"branch": branch}}}}});

    fs::write(meta.join("state.json"), state.to_string()).unwrap();
}

#[test]
fn each_branch_keeps_its_own_counts_in_a_private_file() {
    let meta = tempfile::tempdir().unwrap();

    claim(meta.path(), "feat/1");
    for call in [
        ran(CheckResult::Failed, 9),
        ran(CheckResult::Passed, 5),
        CheckCall::Reused(CheckResult::Passed),
    ] {
        update(meta.path(), "w", "app", 7, |layer| {
            layer.check("cargo test", call, 7);
        })
        .unwrap();
    }
    claim(meta.path(), "feat/2");
    update(meta.path(), "w", "app", 8, |layer| {
        layer.check("cargo test", ran(CheckResult::Killed, 3), 8);
    })
    .unwrap();

    let got = read(meta.path(), "w").unwrap().unwrap();
    let first = &got.layers["app@feat/1"];

    assert_eq!(
        first.checks,
        Some(vec![Check {
            command: "cargo test".to_owned(),
            runs: 2,
            reused: 1,
            last: CheckResult::Passed,
            last_reused: true,
            run_ms: Some(5),
            at: 7,
        }])
    );
    assert_eq!(
        got.layers["app@feat/2"].checks.as_ref().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        (first.receipts.as_ref(), first.benchmarks.as_ref()),
        (None, None)
    );
    let mode = fs::metadata(meta.path().join("outcomes/w.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_later_read_keeps_the_published_url_and_the_retained_file() {
    let receipt = |url: Option<&str>, files: &[&str]| Receipt {
        id: "a".to_owned(),
        title: "Card".to_owned(),
        kind: "screenshot".to_owned(),
        url: url.map(str::to_owned),
        files: files.iter().map(|&file| file.to_owned()).collect(),
        waived: None,
        digest: None,
    };
    let mut layer = Layer::default();

    layer.receipts([receipt(None, &["outcomes/w.files/x.png"])]);
    layer.receipts([receipt(Some("https://example.test/1"), &[])]);
    layer.receipts([receipt(None, &[])]);

    assert_eq!(
        layer.receipts,
        Some(vec![receipt(
            Some("https://example.test/1"),
            &["outcomes/w.files/x.png"]
        )])
    );
}

#[test]
fn a_new_capture_or_a_waiver_drops_the_earlier_reference_and_its_copy() {
    let meta = tempfile::tempdir().unwrap();
    let copy = retain(meta.path(), "w", b"one", "png").unwrap();
    let receipt = |digest: &str, files: Vec<String>, waived: Option<&str>| Receipt {
        id: "a".to_owned(),
        title: "Card".to_owned(),
        kind: "screenshot".to_owned(),
        url: None,
        files,
        waived: waived.map(str::to_owned),
        digest: Some(digest.to_owned()),
    };
    let take = |next: Receipt| {
        update(meta.path(), "w", "app", 1, |layer| layer.receipts([next])).unwrap();
        read(meta.path(), "w").unwrap().unwrap().layers["app@"]
            .receipts
            .clone()
    };

    take(receipt("1", vec![copy.clone()], None));
    let waived = take(receipt("1", Vec::new(), Some("by hand")));
    let recaptured = take(receipt("2", Vec::new(), None));

    assert_eq!(
        waived,
        Some(vec![receipt("1", Vec::new(), Some("by hand"))])
    );
    assert_eq!(recaptured, Some(vec![receipt("2", Vec::new(), None)]));
    assert!(!meta.path().join(copy).exists());
}

#[test]
fn an_unreadable_capture_keeps_the_earlier_reference() {
    let receipt = |digest: Option<&str>, url: Option<&str>| Receipt {
        id: "a".to_owned(),
        title: "Card".to_owned(),
        kind: "screenshot".to_owned(),
        url: url.map(str::to_owned),
        files: Vec::new(),
        waived: None,
        digest: digest.map(str::to_owned),
    };
    let mut layer = Layer::default();

    layer.receipts([receipt(Some("1"), Some("https://example.test/1"))]);
    layer.receipts([receipt(None, None)]);

    assert_eq!(
        layer.receipts,
        Some(vec![receipt(Some("1"), Some("https://example.test/1"))])
    );
}

#[test]
fn a_disposition_lands_on_the_finding_and_a_second_panel_keeps_it() {
    let meta = tempfile::tempdir().unwrap();
    let panel = || {
        update(meta.path(), "w", "app", 1, |layer| {
            layer.review.get_or_insert_default().add(
                ["correctness".to_owned()],
                [Finding {
                    id: "a1".to_owned(),
                    severity: "nit".to_owned(),
                    disposition: Disposition::Open,
                    reason: None,
                    summary: Some("unused import".to_owned()),
                    location: Some("a.rs:3".to_owned()),
                    at: None,
                    by: None,
                }],
            );
        })
        .unwrap();
    };

    panel();
    dispose(
        meta.path(),
        "w",
        2,
        Decider::You,
        &[("a1", Disposition::Dismissed, Some("by design"))],
    )
    .unwrap();
    panel();

    let review = read(meta.path(), "w").unwrap().unwrap().layers["app@"]
        .review
        .clone();
    assert_eq!(
        review,
        Some(Review {
            personas: vec!["correctness".to_owned()],
            findings: vec![Finding {
                id: "a1".to_owned(),
                severity: "nit".to_owned(),
                disposition: Disposition::Dismissed,
                reason: Some("by design".to_owned()),
                summary: Some("unused import".to_owned()),
                location: Some("a.rs:3".to_owned()),
                at: Some(2),
                by: Some("you".to_owned()),
            }],
        })
    );
}

#[test]
fn a_later_pr_read_keeps_the_url_and_takes_the_new_state() {
    let read = |url: Option<&str>, state: &str| PullRequest {
        number: 3,
        url: url.map(str::to_owned),
        state: Some(state.to_owned()),
        ..PullRequest::default()
    };
    let mut layer = Layer::default();

    layer.pull_request(read(Some("https://example.test/3"), "pending"));
    layer.pull_request(read(None, "merged"));

    assert_eq!(
        layer.pr,
        Some(read(Some("https://example.test/3"), "merged"))
    );
}

#[test]
fn a_decision_lands_on_the_layer_that_first_held_the_proposal() {
    let meta = tempfile::tempdir().unwrap();
    let state = |branch: &str| {
        let text =
            format!(r#"{{"workspaces":{{"w":{{"repos":{{"app":{{"branch":"{branch}"}}}}}}}}}}"#);
        fs::write(meta.path().join("state.json"), text).unwrap();
    };
    let found = |decision: &str| Proposal {
        id: 1,
        kind: "docs".to_owned(),
        file: "a.md".to_owned(),
        why: "w".to_owned(),
        decision: decision.to_owned(),
        at: None,
    };

    state("one");
    proposals(meta.path(), "w", 1, &[("app", found("pending"))]).unwrap();
    state("two");
    proposals(meta.path(), "w", 2, &[("app", found("approved"))]).unwrap();

    let layers = read(meta.path(), "w").unwrap().unwrap().layers;
    assert_eq!(layers.keys().collect::<Vec<_>>(), ["app@one"]);
    assert_eq!(
        layers["app@one"].proposals,
        Some(vec![Proposal {
            at: Some(2),
            ..found("approved")
        }])
    );
}

#[test]
fn a_file_over_the_bound_is_not_retained() {
    let meta = tempfile::tempdir().unwrap();
    let over = vec![0; usize::try_from(MAX_FILE_BYTES).unwrap() + 1];

    assert_eq!(retain(meta.path(), "w", &over, "png"), None);
    let kept = retain(meta.path(), "w", b"abc", "txt").unwrap();
    assert_eq!(
        kept,
        "outcomes/w.files/ba7816bf8f01cfea414140de5dae2223.txt"
    );
    assert_eq!(fs::read(meta.path().join(kept)).unwrap(), b"abc");
}

#[test]
fn pruning_drops_the_longest_untouched_and_its_files() {
    let meta = tempfile::tempdir().unwrap();

    for (age, ws) in (0_u64..).zip(["new", "mid", "old"]) {
        update(meta.path(), ws, "app", 1, |_| ()).unwrap();
        fs::File::options()
            .write(true)
            .open(record_path(meta.path(), ws))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age))
            .unwrap();
    }
    retain(meta.path(), "old", b"abc", "txt").unwrap();
    prune(meta.path(), "mid", 2, MAX_TOTAL_BYTES);

    let left = |ws| read(meta.path(), ws).unwrap().is_some();
    assert_eq!((left("new"), left("mid"), left("old")), (true, true, false));
    assert!(!files_dir(meta.path(), "old").exists());
}
