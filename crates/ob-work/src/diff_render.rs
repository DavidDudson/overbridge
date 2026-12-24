//! The full mode of a diff: one repo's `git diff` drawn by delta, else git's own colours (`renderRepo` of `src/panes.ts`).
//! The viewer and `overbridge diff --full` both draw through it.

use std::path::Path;
use std::time::Duration;

use ob_config::Approvals;
use ob_diff::without_comment_hunks;
use serde_json::Value;

use crate::diff_git::DiffGit;

/// The most a full-mode render may take.
const RENDER_LIMIT: Duration = Duration::from_secs(60);

/// The programs that can draw a diff, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Delta,
    Git,
}

/// The best renderer on PATH.
pub(crate) fn pick_tool(git: &dyn DiffGit) -> Tool {
    if git.has_delta() {
        Tool::Delta
    } else {
        Tool::Git
    }
}

/// What a full-mode render is told: the width and layout, the files and what to leave out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Render<'a> {
    pub(crate) columns: usize,
    pub(crate) side_by_side: bool,
    pub(crate) paths: &'a [String],
    /// Lines of context round a change; git's own when none.
    pub(crate) context: Option<u32>,
    pub(crate) ignore_comments: bool,
}

/// What a diff compares: `base` against `target`, or against the worktree when there is none, in `dir`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) dir: &'a Path,
    pub(crate) base: &'a str,
    pub(crate) target: Option<&'a str>,
}

fn diff_args(head: &[&str], at: &Place<'_>, paths: &[String]) -> Vec<String> {
    let mut args: Vec<String> = head.iter().map(|arg| (*arg).to_owned()).collect();

    args.push(at.base.to_owned());
    args.extend(at.target.map(str::to_owned));

    if !paths.is_empty() {
        args.push("--".to_owned());
        args.extend(paths.iter().cloned());
    }

    args
}

/// One repo's diff of `base` against `target` (the worktree when none) in the full mode; empty when nothing changed.
pub(crate) fn render_repo(
    git: &dyn DiffGit,
    at: &Place<'_>,
    tool: Tool,
    render: &Render<'_>,
) -> String {
    let context = render.context.map(|lines| format!("-U{lines}"));
    let mut head = vec![
        "diff",
        "--no-ext-diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--ignore-space-at-eol",
        "--color=always",
    ];

    head.extend(context.as_deref());
    let args = diff_args(&head, at, render.paths);
    let mut raw = git.raw(at.dir, &args, RENDER_LIMIT).unwrap_or_default();

    let mut hidden = Vec::new();

    if render.ignore_comments {
        // the built-in patterns always compile; were one not to, showing the comments loses nothing
        (raw, hidden) = without_comment_hunks(&raw).unwrap_or((raw, hidden));
    }

    if !raw.is_empty() && tool == Tool::Delta {
        // delta rejecting a flag (its options differ between versions) must not read as no changes
        raw = git
            .pipe_delta(at.dir, &raw, render.columns, render.side_by_side)
            .unwrap_or(raw);
    }

    if !hidden.is_empty() {
        // a verdict read from hunks can be wrong (a string that opens above one), so what was left out is named
        raw.push_str("⋯ comment-only changes hidden: ");
        raw.push_str(&hidden.join(", "));
        raw.push('\n');
    }

    raw
}

/// Whether a comment proposal is waiting for the user: the review shows comments, so the diff must too.
fn proposing_comments(meta: &Path, ws: &str) -> bool {
    let Some(Value::Object(batch)) =
        std::fs::read_to_string(meta.join("propose").join(format!("{ws}.json")))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return false;
    };

    batch.get("v") == Some(&Value::from(1))
        && batch
            .get("proposals")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter().any(|proposal| {
                    proposal.get("kind").and_then(Value::as_str) == Some("comments")
                        && matches!(
                            proposal.get("status").and_then(Value::as_str),
                            Some("pending" | "changed")
                        )
                })
            })
}

/// Whether the full diffs leave comment-only changes out: when comments need approval, unless one is up for review.
pub(crate) fn ignores_comments(meta: &Path, ws: &str) -> bool {
    Approvals::read_marker(meta, ws).is_some_and(|set| set.needs("comments"))
        && !proposing_comments(meta, ws)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const HEAD: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n";
    const CHANGE: &str = "-// old\n+// new\n";

    /// Git that records the arguments it is asked for and prints one comment edit.
    struct Fake(RefCell<String>);

    impl DiffGit for Fake {
        fn trimmed(&self, _dir: &Path, _args: &[&str]) -> Option<String> {
            None
        }

        fn raw(&self, _dir: &Path, args: &[String], _limit: Duration) -> Option<String> {
            *self.0.borrow_mut() = args.join(" ");

            Some(format!("{HEAD}{CHANGE}"))
        }

        fn tree(&self, _dir: &Path) -> Option<String> {
            None
        }
    }

    #[rstest]
    #[case(None, false, "", &[HEAD, CHANGE])]
    #[case(Some(5), true, " -U5", &["⋯ comment-only changes hidden: a.rs\n"])]
    fn the_full_diff_takes_its_context_and_can_leave_comments_out(
        #[case] context: Option<u32>,
        #[case] ignore_comments: bool,
        #[case] flag: &str,
        #[case] want: &[&str],
    ) {
        let git = Fake(RefCell::default());
        let at = Place {
            dir: Path::new("."),
            base: "main",
            target: None,
        };
        let render = Render {
            columns: 80,
            side_by_side: false,
            paths: &[],
            context,
            ignore_comments,
        };

        assert_eq!(render_repo(&git, &at, Tool::Git, &render), want.concat());
        assert_eq!(
            *git.0.borrow(),
            format!(
                "diff --no-ext-diff --src-prefix=a/ --dst-prefix=b/ --ignore-space-at-eol --color=always{flag} main"
            )
        );
    }
}
