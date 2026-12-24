//! The full mode of a diff: one repo's `git diff` drawn by difftastic, else delta, else git's own colours (`renderRepo` of `src/panes.ts`).
//! The viewer and `overbridge diff --full` both draw through it.

use std::path::Path;
use std::time::Duration;

use ob_config::Approvals;
use serde_json::Value;

use crate::diff_git::DiffGit;

/// difftastic's side-by-side layout needs at least this many columns; narrower views get its inline display.
const DIFFT_SIDE_BY_SIDE_MIN_COLUMNS: usize = 100;

/// The most a full-mode render may take.
const RENDER_LIMIT: Duration = Duration::from_secs(60);

/// The programs that can draw a diff, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Difft,
    Delta,
    Git,
}

/// The best renderer on PATH.
pub(crate) fn pick_tool(git: &dyn DiffGit) -> Tool {
    if git.difft() {
        Tool::Difft
    } else if git.has_delta() {
        Tool::Delta
    } else {
        Tool::Git
    }
}

/// What a full-mode render is told: the width and layout, the files, and the options difftastic gets.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Render<'a> {
    pub(crate) columns: usize,
    pub(crate) side_by_side: bool,
    pub(crate) paths: &'a [String],
    /// Lines of context round a change; difftastic's own when none.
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
    if tool == Tool::Difft {
        let args = diff_args(
            &["-c", "diff.external=difft", "diff", "--ext-diff"],
            at,
            render.paths,
        );
        let width = render.columns.to_string();
        let context = render.context.map(|lines| lines.to_string());
        let display = if render.side_by_side && render.columns >= DIFFT_SIDE_BY_SIDE_MIN_COLUMNS {
            "side-by-side-show-both"
        } else {
            "inline"
        };
        let mut env = vec![
            ("DFT_COLOR", "always"),
            ("DFT_WIDTH", width.as_str()),
            ("DFT_DISPLAY", display),
        ];

        if let Some(lines) = &context {
            env.push(("DFT_CONTEXT", lines.as_str()));
        }

        if render.ignore_comments {
            env.push(("DFT_IGNORE_COMMENTS", "true"));
        }

        if let Some(text) = git.raw(at.dir, &args, &env, RENDER_LIMIT) {
            return text;
        }

        // difft missing or crashed: an empty result would read as no changes, so show the plain diff instead
        return render_repo(
            git,
            at,
            if git.has_delta() {
                Tool::Delta
            } else {
                Tool::Git
            },
            render,
        );
    }
    let args = diff_args(&["diff", "-w", "--color=always"], at, render.paths);
    let raw = git
        .raw(at.dir, &args, &[], RENDER_LIMIT)
        .unwrap_or_default();

    if raw.is_empty() || tool == Tool::Git {
        return raw;
    }

    // delta rejecting a flag (its options differ between versions) must not read as no changes
    git.pipe_delta(at.dir, &raw, render.columns, render.side_by_side)
        .unwrap_or(raw)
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
