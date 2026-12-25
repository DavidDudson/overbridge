use std::cell::RefCell;
use std::path::Path;

use ob_propose::{
    ApplyMode, Batch, Kind, ModelError, NewProposal, Status, add, read_batch, update_batch,
};
use ob_propose_ui::{ActDeps, Action, act};
use pretty_assertions::assert_eq;

fn seed(meta: &Path, applied: bool) {
    let item = NewProposal {
        dir: "/repo".to_owned(),
        file: "README.md".to_owned(),
        kind: Kind::Docs,
        why: "why".to_owned(),
        diff: "--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n".to_owned(),
        applied,
    };

    drop(update_batch::<ModelError>(meta, "work", |batch: Batch| {
        Ok(add(&batch, vec![item]).0)
    }));
}

struct Calls {
    applied: RefCell<Vec<&'static str>>,
    typed: RefCell<Vec<String>>,
}

fn run(meta: &Path, action: &Action, fail: Option<&str>, waiter_alive: bool) -> Calls {
    let calls = Calls {
        applied: RefCell::new(Vec::new()),
        typed: RefCell::new(Vec::new()),
    };
    let apply = |_: &Path, _: &str, mode: ApplyMode| {
        calls.applied.borrow_mut().push(match mode {
            ApplyMode::Apply | ApplyMode::Exact => "apply",
            ApplyMode::Revert => "revert",
            ApplyMode::CheckApply => "check",
            ApplyMode::CheckRevert => "check-revert",
            ApplyMode::Held => "held",
        });

        fail.map(str::to_owned)
    };
    let edit = |_: &Path, _: u64| None;
    let alive = |_: u32| waiter_alive;
    let type_text = |text: &str| {
        calls.typed.borrow_mut().push(text.to_owned());

        true
    };
    let deps = ActDeps {
        meta,
        ws: "work",
        apply: &apply,
        edit: &edit,
        alive: &alive,
        type_text: &type_text,
        send: &|_, _| None,
    };

    drop(act(&deps, 1, 0, action));

    calls
}

#[test]
fn approve_applies_the_diff_and_records_it() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);

    let calls = run(meta.path(), &Action::Approve, None, false);
    let batch = read_batch(meta.path(), "work");

    assert_eq!(calls.applied.borrow().as_slice(), ["apply"]);
    assert_eq!(
        batch
            .proposals
            .first()
            .map(|proposal| (proposal.status, proposal.applied)),
        Some((Status::Approved, true))
    );
}

#[test]
fn a_failed_apply_leaves_the_proposal_pending_with_the_error() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);
    run(meta.path(), &Action::Approve, Some("patch failed"), false);

    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(
        first.map(|proposal| (proposal.status, proposal.error)),
        Some((Status::Pending, Some("patch failed".to_owned())))
    );
}

#[test]
fn deny_takes_an_applied_diff_back_out() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), true);

    let calls = run(meta.path(), &Action::Deny, None, false);
    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(calls.applied.borrow().as_slice(), ["revert"]);
    assert_eq!(
        first.map(|proposal| (proposal.status, proposal.applied)),
        Some((Status::Denied, false))
    );
}

#[test]
fn a_change_note_is_typed_to_the_agent_unless_a_review_call_waits() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);

    let calls = run(
        meta.path(),
        &Action::Change("shorter".to_owned()),
        None,
        false,
    );
    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(
        calls.typed.borrow().as_slice(),
        [
            "The user wants proposal 1 (README.md) changed: shorter. Revise it with the propose_update tool, then call propose_review again."
        ]
    );
    assert_eq!(
        first.map(|proposal| (proposal.status, proposal.reported)),
        Some((Status::Changed, Some(true)))
    );
}

#[test]
fn a_decision_on_a_revision_the_agent_replaced_is_ignored() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);

    let apply = |_: &Path, _: &str, _: ApplyMode| None;
    let edit = |_: &Path, _: u64| None;
    let alive = |_: u32| false;
    let type_text = |_: &str| true;
    let deps = ActDeps {
        meta: meta.path(),
        ws: "work",
        apply: &apply,
        edit: &edit,
        alive: &alive,
        type_text: &type_text,
        send: &|_, _| None,
    };

    drop(act(&deps, 1, 7, &Action::Approve));

    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(first.map(|proposal| proposal.status), Some(Status::Pending));
}

#[test]
fn approving_a_change_already_in_the_file_settles_it_without_touching_it() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);

    let asked = RefCell::new(Vec::new());
    let apply = |_: &Path, _: &str, mode: ApplyMode| {
        asked.borrow_mut().push(mode);

        matches!(mode, ApplyMode::Exact).then(|| "patch does not apply".to_owned())
    };
    let edit = |_: &Path, _: u64| None;
    let alive = |_: u32| false;
    let type_text = |_: &str| true;
    let deps = ActDeps {
        meta: meta.path(),
        ws: "work",
        apply: &apply,
        edit: &edit,
        alive: &alive,
        type_text: &type_text,
        send: &|_, _| None,
    };

    drop(act(&deps, 1, 0, &Action::Approve));

    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(
        asked.borrow().as_slice(),
        [ApplyMode::Exact, ApplyMode::Held]
    );
    assert_eq!(
        first.map(|proposal| (proposal.status, proposal.error)),
        Some((Status::Approved, None))
    );
}

#[rstest::rstest]
#[case::made_by_hand("b\n", "@@ -1 +1 @@\n-a\n+b\n", Status::Approved, "b\n")]
#[case::appended_by_hand(
    "a\nb\nnew\n",
    "@@ -1,2 +1,3 @@\n a\n b\n+new\n",
    Status::Approved,
    "a\nb\nnew\n"
)]
#[case::deleted_line_since_reworded(
    "a\nb\nreworded\nc\nd\n\nb\nc\n",
    "@@ -1,5 +1,4 @@\n a\n b\n-old\n c\n d\n",
    Status::Pending,
    "a\nb\nreworded\nc\nd\n\nb\nc\n"
)]
fn approve_against_real_git_never_duplicates_or_invents_a_change(
    #[case] before: &str,
    #[case] hunk: &str,
    #[case] status: Status,
    #[case] after: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let meta = tempfile::tempdir()?;
    let repo = tempfile::tempdir()?;

    std::fs::write(repo.path().join("f.md"), before)?;

    let item = NewProposal {
        dir: repo.path().to_string_lossy().into_owned(),
        file: "f.md".to_owned(),
        kind: Kind::Docs,
        why: "why".to_owned(),
        diff: format!("--- a/f.md\n+++ b/f.md\n{hunk}"),
        applied: false,
    };

    update_batch::<ModelError>(meta.path(), "work", |batch| Ok(add(&batch, vec![item]).0))?;

    let deps = ActDeps {
        meta: meta.path(),
        ws: "work",
        apply: &ob_propose::apply_diff,
        edit: &|_, _| None,
        alive: &|_| false,
        type_text: &|_| true,
        send: &|_, _| None,
    };

    drop(act(&deps, 1, 0, &Action::Approve));

    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(
        (
            first.map(|proposal| proposal.status),
            std::fs::read_to_string(repo.path().join("f.md"))?
        ),
        (Some(status), after.to_owned())
    );

    Ok(())
}

#[test]
fn a_failed_editor_leaves_a_change_the_pane_never_applied_unapplied() {
    let Ok(meta) = tempfile::tempdir() else {
        return;
    };

    seed(meta.path(), false);

    let apply = |_: &Path, _: &str, mode: ApplyMode| {
        (!matches!(mode, ApplyMode::Held)).then(|| "patch does not apply".to_owned())
    };
    let edit = |_: &Path, _: u64| Some("no editor".to_owned());
    let alive = |_: u32| false;
    let type_text = |_: &str| true;
    let deps = ActDeps {
        meta: meta.path(),
        ws: "work",
        apply: &apply,
        edit: &edit,
        alive: &alive,
        type_text: &type_text,
        send: &|_, _| None,
    };

    drop(act(&deps, 1, 0, &Action::Edit));

    let first = read_batch(meta.path(), "work").proposals.into_iter().next();

    assert_eq!(
        first.map(|proposal| (proposal.status, proposal.applied)),
        Some((Status::Pending, false))
    );
}
