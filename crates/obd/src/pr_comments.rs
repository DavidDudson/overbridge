//! The comment pass of the watch tick: reads the comments of watched PRs that moved and puts each new one in the
//! owning workspace's inbox. The rules are `ob_watch`'s.

use std::path::{Path, PathBuf};

use ob_fs::inbox::{Once, priority_of, push_once, regroup};
use ob_fs::{SystemPace, read_json, write_atomic};
use ob_inbox::Sender;
use ob_inbox::file_comments;
use ob_proto::state::{State, TaskComment};
use ob_watch::{
    CommentLedger, CommentTarget, Older, PrFacts, PrLedger, PrPage, comment_body, comment_summary,
    comment_targets, comments_query, fresh_comments, parse_comments, task_comment,
};

/// PR feedback wakes and thaws its workspace, and awaits acknowledgement.
const CATEGORY: &str = "review-feedback";

/// What the pass did for one PR.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Delivered {
    pub(crate) target: CommentTarget,
    /// Events written; none when the read or a write failed, so the next tick asks again.
    pub(crate) sent: Option<usize>,
}

fn file(meta: &Path) -> PathBuf {
    meta.join("pr-comments.json")
}

/// `rows` is the whole @prs list. Only when it is `complete`, records of PRs no longer watched are dropped.
pub(crate) fn run(
    meta: &Path,
    now: u64,
    state: &State,
    (rows, complete): (&[PrFacts], bool),
    read: impl FnOnce(&str) -> String,
) -> Vec<Delivered> {
    let path = file(meta);
    let mut ledger = match read_json::<CommentLedger>(&path) {
        Ok(held) => held.unwrap_or_else(|| CommentLedger {
            started: now,
            ..CommentLedger::default()
        }),
        // never overwrite what cannot be read: a fresh ledger would skip comments posted since the last pass
        Err(err) => {
            tracing::warn!("watch: could not read {}: {err}", path.display());
            return Vec::new();
        }
    };
    if ledger.edits_from == 0 {
        ledger.edits_from = now;
    }
    let targets = comment_targets(state, rows, &ledger);
    let replies = if targets.is_empty() {
        Vec::new()
    } else {
        parse_comments(&read(&comments_query(&targets)), &targets)
    };
    let delivered: Vec<Delivered> = targets
        .into_iter()
        .zip(replies)
        .map(|(target, page)| {
            let held = ledger
                .prs
                .entry(target.key.clone())
                .or_insert_with(|| PrLedger {
                    from: target.turn_at,
                    ..PrLedger::default()
                });
            held.tried = now;
            let sent = page.and_then(|PrPage { comments, older }| {
                let fresh: Vec<_> = fresh_comments(&comments, &target).collect();
                let group = [format!("review:{}#{}", target.slug, target.pr)];
                let written: Vec<&&_> = fresh
                    .iter()
                    .filter(|comment| {
                        let once = Once {
                            id: &format!("comment:{}", comment.key()),
                            category: CATEGORY,
                            priority: priority_of(CATEGORY).unwrap_or_default(),
                            summary: &comment_summary(&target.slug, target.pr, comment),
                            body: &comment_body(comment),
                            sender: Sender::Watch.key(),
                        };
                        push_once(meta, &target.ws, &once, &SystemPace)
                            && regroup(meta, &target.ws, once.id, &group, &SystemPace)
                    })
                    .collect();
                let all = written.len() == fresh.len();
                let count = written.len();
                // owned before `seen` changes: `written` borrows it
                let (ids, filed): (Vec<_>, Vec<_>) = written
                    .iter()
                    .map(|comment| {
                        let filed = task_comment(&target.slug, target.pr, comment);

                        (comment.key(), filed)
                    })
                    .unzip();
                held.seen.extend(ids);
                let new: Vec<_> = filed
                    .into_iter()
                    .filter(|one: &TaskComment| held.comments.iter().all(|old| old.id != one.id))
                    .collect();
                held.comments.extend(new);
                // a failed write keeps the page to read again
                if all {
                    queue(held, target.older.as_ref(), older);
                }
                all.then_some(count)
            });
            if sent.is_some() {
                held.updated.clone_from(&target.updated);
            }
            Delivered { target, sent }
        })
        .collect();
    sync_triage(meta, state, &mut ledger);
    if complete {
        ledger.prs.retain(|key, _| {
            state
                .watching
                .as_ref()
                .is_some_and(|all| all.contains_key(key))
        });
    }
    match serde_json::to_vec(&ledger) {
        Ok(body) => {
            if let Err(err) = write_atomic(&path, &body) {
                tracing::warn!("watch: could not write {}: {err}", path.display());
            }
        }
        Err(err) => tracing::warn!("watch: could not write {}: {err}", path.display()),
    }
    delivered
}

/// Drops the page just read and adds the ones it found, each cursor once.
fn queue(held: &mut PrLedger, read: Option<&Older>, found: Vec<Older>) {
    held.older.retain(|page| Some(page) != read);
    let added: Vec<_> = found
        .into_iter()
        .filter(|page| !held.older.contains(page))
        .collect();
    held.older.extend(added);
}

/// Puts each PR's delivered comments on its triage task and keeps what that task holds, outcomes included, so a
/// removed workspace that comes back gets them again.
fn sync_triage(meta: &Path, state: &State, ledger: &mut CommentLedger) {
    for (key, held) in &mut ledger.prs {
        let Some(entry) = state.watching.as_ref().and_then(|all| all.get(key)) else {
            continue;
        };
        if held.comments.is_empty() {
            continue;
        }
        let at = format!("{}#{}", entry.slug, entry.pr);

        match file_comments(meta, &entry.ws, &at, &held.comments, &SystemPace) {
            Ok(Some(on_task)) => held.comments = on_task,
            Ok(None) => {}
            Err(err) => tracing::warn!("watch: {at}: could not file review comments: {err}"),
        }
    }
}

#[cfg(test)]
#[path = "pr_comments_tests.rs"]
mod tests;
