//! `propose-ui decide <id> <rev> <approve|deny|change|edit> [--note text]`: one review-pane decision without a
//! terminal.
//!
//! The daemon runs this as the `proposal.decide` action, so apply, batch write and revise message happen in one place.
//!
//! It fails on a proposal revised or decided meanwhile, so two approvers cannot apply a diff twice. `edit` applies the
//! diff and marks the proposal edited; the pane opens the editor.

use ob_propose::{Status, lock_decisions};

use crate::act::{ActDeps, act_noted};
use crate::ui::Action;

const USAGE: &str =
    "usage: propose-ui decide <id> <rev> <approve|deny|change|edit|rewrite> [--note text]";

type Parsed = (u64, u64, Action, Option<String>);

fn number(word: &str) -> Result<u64, String> {
    word.parse()
        .map_err(|_unreadable| format!("{word} is not a number. {USAGE}"))
}

fn parse(words: &[String]) -> Result<Parsed, String> {
    let [id, rev, verdict, rest @ ..] = words else {
        return Err(USAGE.to_owned());
    };
    let note = match rest {
        [] => None,
        [flag, note] if flag == "--note" && !note.trim().is_empty() => Some(note.clone()),
        _ => return Err(USAGE.to_owned()),
    };
    let (action, note) = match (verdict.as_str(), note) {
        ("approve", note) => (Action::Approve, note),
        ("deny", note) => (Action::Deny, note),
        ("edit", None) => (Action::Edit, None),
        ("change", Some(note)) => (Action::Change(note), None),
        ("rewrite", Some(body)) => (Action::Rewrite(body), None),
        _ => return Err(USAGE.to_owned()),
    };

    Ok((number(id)?, number(rev)?, action, note))
}

/// Returns the word for what the proposal became.
///
/// # Errors
/// Not a decision, the proposal changed or was decided, or the apply failed.
pub fn decide(deps: &ActDeps<'_>, words: &[String]) -> Result<String, String> {
    let (id, rev, action, note) = parse(words)?;
    let _one_at_a_time = lock_decisions(deps.meta, deps.ws)?;
    let batch = act_noted(deps, id, rev, &action, note.as_deref())
        .ok_or_else(|| format!("proposal {id} changed or was already decided"))?;
    let proposal = batch
        .proposals
        .iter()
        .find(|item| item.id == id)
        .ok_or_else(|| format!("proposal {id} is gone"))?;

    match (&proposal.status, &proposal.error) {
        (Status::Pending, Some(why)) => Err(why.clone()),
        (status, _) => Ok(status.word().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;

    use ob_propose::{
        ApplyMode, Kind, ModelError, NewProposal, NewReply, ReplyTarget, add, add_reply,
        read_batch, update_batch,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    const WS: &str = "w1";

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn seeded(meta: &Path) {
        let item = NewProposal {
            dir: "/repo".to_owned(),
            file: "a.md".to_owned(),
            kind: Kind::Docs,
            why: "why".to_owned(),
            diff: "--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-a\n+b\n".to_owned(),
            applied: false,
        };

        update_batch::<ModelError>(meta, WS, |batch| Ok(add(&batch, vec![item]).0)).expect("seed");
    }

    struct World {
        applies: RefCell<Vec<ApplyMode>>,
        typed: RefCell<Vec<String>>,
        fail_apply: bool,
        sent: RefCell<Vec<(String, String)>>,
        refuse_send: bool,
    }

    fn run(world: &World, meta: &Path, text: &str) -> Result<String, String> {
        let apply = |_dir: &Path, _diff: &str, mode: ApplyMode| {
            world.applies.borrow_mut().push(mode);
            world.fail_apply.then(|| "patch does not apply".to_owned())
        };
        let type_text = |text: &str| {
            world.typed.borrow_mut().push(text.to_owned());
            true
        };
        let send = |reply: &ReplyTarget| {
            world
                .sent
                .borrow_mut()
                .push((reply.thread.clone(), reply.body.clone()));
            world.refuse_send.then(|| "offline".to_owned())
        };
        let deps = ActDeps {
            meta,
            ws: WS,
            apply: &apply,
            edit: &|_file, _line| None,
            alive: &|_pid| false,
            type_text: &type_text,
            send: &send,
        };

        decide(&deps, &words(text))
    }

    fn world(fail_apply: bool) -> World {
        World {
            applies: RefCell::new(vec![]),
            typed: RefCell::new(vec![]),
            fail_apply,
            sent: RefCell::new(vec![]),
            refuse_send: false,
        }
    }

    fn seeded_reply(meta: &Path) {
        let new = NewReply {
            thread: "PRRT_1".to_owned(),
            place: "o/r#7 a.rs:4".to_owned(),
            comments: vec![("ann".to_owned(), "why?".to_owned())],
            body: "because".to_owned(),
            why: "answers it".to_owned(),
        };

        update_batch::<ModelError>(meta, WS, |batch| Ok(add_reply(&batch, new).0)).expect("seed");
    }

    #[test]
    fn a_reply_is_sent_only_on_approval_and_as_last_rewritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = world(false);

        seeded_reply(dir.path());
        let rewritten = run(&item, dir.path(), "1 0 rewrite --note fixed");
        let unsent = item.sent.borrow().len();
        let stale = run(&item, dir.path(), "1 0 approve");
        let approved = run(&item, dir.path(), "1 1 approve");

        assert_eq!(
            (rewritten, unsent, stale.is_err(), approved),
            (Ok("pending".to_owned()), 0, true, Ok("approved".to_owned()))
        );
        assert_eq!(
            *item.sent.borrow(),
            vec![("PRRT_1".to_owned(), "fixed".to_owned())]
        );
        assert_eq!(
            read_batch(dir.path(), WS).proposals[0].diff,
            "@@ o/r#7 a.rs:4 @@\n ann wrote:\n   why?\n+fixed"
        );
    }

    #[test]
    fn a_denied_reply_is_never_sent_and_a_failed_send_stays_pending() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut item = world(false);

        item.refuse_send = true;
        seeded_reply(dir.path());
        let failed = run(&item, dir.path(), "1 0 approve");
        let denied = run(&item, dir.path(), "1 0 deny");

        assert_eq!(
            (failed, denied, item.sent.borrow().len()),
            (Err("offline".to_owned()), Ok("denied".to_owned()), 1)
        );
    }

    #[test]
    fn two_approvals_of_one_proposal_apply_the_diff_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = world(false);

        seeded(dir.path());
        let first = run(&item, dir.path(), "1 0 approve");
        let second = run(&item, dir.path(), "1 0 approve");

        assert_eq!(
            (first, second, item.applies.borrow().len()),
            (
                Ok("approved".to_owned()),
                Err("proposal 1 changed or was already decided".to_owned()),
                1
            )
        );
    }

    #[test]
    fn an_edit_applies_the_diff_once_and_marks_it_edited() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = world(false);

        seeded(dir.path());
        let first = run(&item, dir.path(), "1 0 edit");
        let second = run(&item, dir.path(), "1 0 approve");

        assert_eq!(
            (first, second, item.applies.borrow().len()),
            (
                Ok("edited".to_owned()),
                Err("proposal 1 changed or was already decided".to_owned()),
                1
            )
        );
    }

    #[test]
    fn a_failed_apply_leaves_the_proposal_pending_and_says_why() {
        let dir = tempfile::tempdir().expect("tempdir");

        seeded(dir.path());
        let got = run(&world(true), dir.path(), "1 0 approve");

        assert_eq!(
            (got, read_batch(dir.path(), WS).proposals[0].status),
            (Err("patch does not apply".to_owned()), Status::Pending)
        );
    }

    #[test]
    fn a_change_types_the_revise_message_and_a_stale_revision_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = world(false);

        seeded(dir.path());
        let stale = run(&item, dir.path(), "1 7 deny");
        let changed = run(&item, dir.path(), "1 0 change --note shorter");

        assert_eq!(
            (stale.is_err(), changed, item.typed.borrow().len()),
            (true, Ok("changed".to_owned()), 1)
        );
    }

    #[test]
    fn a_noted_decision_keeps_the_note_and_tells_an_agent_that_is_not_waiting() {
        for (verdict, word) in [("approve", "approved"), ("deny", "denied")] {
            let dir = tempfile::tempdir().expect("tempdir");
            let item = world(false);

            seeded(dir.path());
            let words = [
                "1".to_owned(),
                "0".to_owned(),
                verdict.to_owned(),
                "--note".to_owned(),
                "line 1: why".to_owned(),
            ];
            let apply = |_: &Path, _: &str, _: ApplyMode| None;
            let type_text = |text: &str| {
                item.typed.borrow_mut().push(text.to_owned());
                true
            };
            let got = decide(
                &ActDeps {
                    meta: dir.path(),
                    ws: WS,
                    apply: &apply,
                    edit: &|_, _| None,
                    alive: &|_| false,
                    type_text: &type_text,
                    send: &|_| None,
                },
                &words,
            );

            assert_eq!(got, Ok(word.to_owned()));
            assert_eq!(
                read_batch(dir.path(), WS).proposals[0].note.as_deref(),
                Some("line 1: why")
            );
            assert_eq!(
                *item.typed.borrow(),
                [format!(
                    "The user {word} proposal 1 (a.md) with notes: line 1: why."
                )]
            );
        }
    }

    #[test]
    fn words_that_are_not_a_decision_are_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let item = world(false);

        seeded(dir.path());

        for text in [
            "",
            "1 1",
            "x 1 approve",
            "1 1 maybe",
            "1 1 change",
            "1 1 approve now",
        ] {
            assert!(
                run(&item, dir.path(), text).is_err(),
                "{text:?} must be refused"
            );
        }
        assert_eq!(item.applies.borrow().len(), 0);
    }

    #[test]
    fn a_second_decision_waits_while_one_is_applying() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        let held = RefCell::new(None);
        let apply = |_: &Path, _: &str, _: ApplyMode| {
            let lock = meta.join("propose").join(format!("{WS}.json.decide.lock"));
            *held.borrow_mut() = Some(lock.exists());
            None
        };
        let deps = ActDeps {
            meta,
            ws: WS,
            apply: &apply,
            edit: &|_, _| None,
            alive: &|_| false,
            type_text: &|_| true,
            send: &|_| None,
        };

        seeded(meta);

        assert_eq!(
            decide(&deps, &words("1 0 approve")),
            Ok("approved".to_owned())
        );
        assert_eq!(*held.borrow(), Some(true));
    }
}
