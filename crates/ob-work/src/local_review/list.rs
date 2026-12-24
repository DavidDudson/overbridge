//! The list of workspaces awaiting review: which they are and how the list is drawn. A workspace is listed when its mark names heads and
//! every named repo is still at that commit with no PR, or when it is iceboxed for local review. The pane reads `state.json` itself.

use std::cmp::Ordering;
use std::path::Path;

use ob_cli::natural::{compare, judgeable};
use ob_proto::gui::{ReviewRow, Risk};
use ob_proto::state::review_approved;
use ob_stacks::worktree_path;
use ob_termtext::{
    Color, bold, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, strip_control,
};
use ob_worklist::age;
use serde::Deserialize;
use serde_json::Value;

const EMPTY: &str =
    "nothing awaits local review. A workspace lands here once its agent marks the work ready";
const LEGEND: &str = "j/k move   g/G ends   ⏎ review chunk by chunk   z thaw   d drop from this list   r refresh   q quit";
/// A removal with no pid counts as running this long.
const REMOVING_GRACE_MS: u64 = 30_000;
const LOCAL_REVIEW: &str = "local review";
const WS_COLUMNS: usize = 24;
const AGE_COLUMNS: usize = 4;
const STATE_COLUMNS: usize = 7;

/// Rows the list spends on its frame, the header and the footer.
pub(super) const CHROME: usize = 4;

#[derive(Deserialize)]
struct WorkspaceIn {
    iceboxed: Option<IceboxIn>,
    removing: Option<RemovingIn>,
    #[serde(rename = "localReview")]
    local_review: Option<MarkIn>,
}

#[derive(Deserialize)]
struct IceboxIn {
    since: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct RemovingIn {
    pid: Option<i64>,
    since: String,
}

#[derive(Deserialize)]
struct MarkIn {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    at: String,
    #[serde(default)]
    heads: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    risks: Vec<Risk>,
}

fn is_removing(removing: &RemovingIn, now_ms: u64, alive: &dyn Fn(u32) -> bool) -> bool {
    if let Some(pid) = removing.pid {
        return u32::try_from(pid).is_ok_and(alive);
    }

    ob_gh::parse_utc(&removing.since)
        .is_some_and(|since| now_ms.saturating_sub(since) < REMOVING_GRACE_MS)
}

/// The mark names heads, and every repo it names is still at that commit with no PR.
fn mark_holds(
    mark: &MarkIn,
    repos: &serde_json::Map<String, Value>,
    head_of: &dyn Fn(&str) -> Option<String>,
) -> bool {
    !mark.heads.is_empty()
        && mark.heads.iter().all(|(repo, sha)| {
            repos
                .get(repo)
                .is_some_and(|claim| claim.get("pr").is_none_or(Value::is_null))
                && head_of(repo).as_ref() == Some(sha)
        })
}

fn order(left: &ReviewRow, right: &ReviewRow) -> Ordering {
    right.since.cmp(&left.since).then_with(|| {
        if judgeable(&left.ws) && judgeable(&right.ws) {
            compare(&left.ws, &right.ws)
        } else {
            left.ws.cmp(&right.ws)
        }
    })
}

/// The rows of `state`, with `head_of(ws, repo)` the commit a worktree is at.
pub(super) fn review_rows(
    state: &Value,
    now_ms: u64,
    alive: &dyn Fn(u32) -> bool,
    head_of: &dyn Fn(&str, &str) -> Option<String>,
) -> Vec<ReviewRow> {
    let Some(workspaces) = state.get("workspaces").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut rows: Vec<ReviewRow> = workspaces
        .iter()
        .filter_map(|(ws, record)| {
            let item: WorkspaceIn = serde_json::from_value(record.clone()).ok()?;
            let iceboxed = item
                .iceboxed
                .as_ref()
                .is_some_and(|ice| ice.reason.as_deref() == Some(LOCAL_REVIEW));
            let repos = record.get("repos").and_then(Value::as_object);
            let live = item
                .local_review
                .as_ref()
                .zip(repos)
                .is_some_and(|(mark, claims)| mark_holds(mark, claims, &|repo| head_of(ws, repo)));
            let removing = item
                .removing
                .as_ref()
                .is_some_and(|run| is_removing(run, now_ms, alive));

            if !iceboxed && (item.iceboxed.is_some() || removing || !live) {
                return None;
            }

            let since = if iceboxed {
                item.iceboxed.and_then(|ice| ice.since)
            } else {
                item.local_review.as_ref().map(|mark| mark.at.clone())
            };
            let claims = repos
                .into_iter()
                .flatten()
                .map(|(repo, claim)| {
                    let branch = claim.get("branch").and_then(Value::as_str);

                    format!("{repo}:{}", branch.unwrap_or("?"))
                })
                .collect();
            let mark = item.local_review;

            Some(ReviewRow {
                ws: ws.clone(),
                summary: mark.as_ref().map_or_default(|read| read.summary.clone()),
                since: since.unwrap_or_default(),
                claims,
                iceboxed,
                risks: mark.map_or_default(|read| read.risks),
            })
        })
        .collect();

    rows.retain(|row| !review_approved(state, &row.ws, Some(&row.since)));
    rows.sort_by(order);

    rows
}

/// Why `state.json` could not be read.
#[derive(Debug, thiserror::Error)]
pub(super) enum Fault {
    #[error("state.json: {0}")]
    Read(#[from] std::io::Error),
    #[error("state.json: {0}")]
    Parse(#[from] serde_json::Error),
}

/// The rows of `state.json` under `meta`, or why it could not be read.
pub(super) fn read_rows(meta: &Path, now_ms: u64) -> Result<(Vec<ReviewRow>, Value), Fault> {
    let text = std::fs::read_to_string(meta.join("state.json"))?;
    let state: Value = serde_json::from_str(&text)?;
    let root = meta.parent().unwrap_or(meta);
    let rows = review_rows(&state, now_ms, &ob_view::read::pid_alive, &|ws, repo| {
        crate::git::run(&worktree_path(root, ws, repo), &["rev-parse", "HEAD"])
    });

    Ok((rows, state))
}

/// What the list draws besides its rows.
pub(super) struct ListView<'a> {
    pub(super) selected: usize,
    pub(super) offset: usize,
    pub(super) height: usize,
    pub(super) width: usize,
    pub(super) message: &'a str,
    pub(super) now_ms: i64,
}

/// The list screen: a frame with a row per workspace, a footer and the count.
pub(super) fn render(rows: &[ReviewRow], view: &ListView<'_>) -> Vec<String> {
    let inner = view.width.saturating_sub(4);
    let body = view.height.saturating_sub(CHROME).max(1);
    let head = format!(
        "{} {} {} summary",
        cell("workspace", WS_COLUMNS),
        cell("age", AGE_COLUMNS),
        cell("state", STATE_COLUMNS)
    );
    let visible: Vec<&ReviewRow> = rows.iter().skip(view.offset).take(body).collect();
    let mut lines = vec![
        box_top("Local review", view.width),
        box_row(&dim(&fit(&head, inner))),
    ];

    for (at, row) in visible.iter().enumerate() {
        let name: String = row.ws.chars().take(WS_COLUMNS).collect();
        let summary = strip_control(&row.summary);
        let text = fit(
            &format!(
                "{} {} {} {}",
                cell(&name, WS_COLUMNS),
                cell(&age(&row.since, view.now_ms), AGE_COLUMNS),
                cell(if row.iceboxed { "iced" } else { "open" }, STATE_COLUMNS),
                if summary.is_empty() {
                    row.claims.join("  ")
                } else {
                    summary
                }
            ),
            inner,
        );

        lines.push(box_row(
            &if view.offset.saturating_add(at) == view.selected {
                inverse(&text)
            } else {
                text
            },
        ));
    }

    for at in 0..body.saturating_sub(visible.len()) {
        lines.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(EMPTY, inner))
        } else {
            fit("", inner)
        }));
    }

    lines.push(box_row(&if view.message.starts_with("error: ") {
        colorize(&fit(view.message, inner), Color::Red)
    } else if view.message.is_empty() {
        dim(&fit(LEGEND, inner))
    } else {
        bold(&fit(view.message, inner))
    }));
    lines.push(box_bottom(
        view.width,
        &format!("{} awaiting", rows.len()),
        if rows.is_empty() {
            Color::Blue
        } else {
            Color::Purple
        },
    ));

    lines
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_approved_row_leaves_the_list() {
        let state = json!({
            "reviewApproved": { "done": "t1", "held": "t2" },
            "workspaces": {
                "done": { "repos": { "app": {} }, "localReview": { "summary": "s", "at": "t1", "heads": { "app": "aaa" } } },
                "held": { "repos": { "app": {} }, "iceboxed": { "since": "t2", "reason": "local review" } },
                "again": { "repos": { "app": {} }, "localReview": { "summary": "s", "at": "t3", "heads": { "app": "aaa" } } },
            },
        });
        let rows = review_rows(&state, 0, &|_| false, &|_, _| Some("aaa".to_owned()));

        assert_eq!(
            rows.iter().map(|row| row.ws.as_str()).collect::<Vec<_>>(),
            ["again"]
        );
    }

    #[test]
    fn a_live_mark_and_a_local_review_icebox_list_newest_first() {
        let state = json!({ "workspaces": {
            "live": { "repos": { "app": { "branch": "a" } }, "localReview": { "summary": "s", "at": "2026-12-01T10:00:00Z", "heads": { "app": "aaa" } } },
            "kept": { "repos": { "app": {} }, "iceboxed": { "since": "2026-12-09T00:00:00Z", "reason": "local review" }, "localReview": { "summary": "held", "at": "x", "heads": { "app": "zzz" } } },
            "moved": { "repos": { "app": {} }, "localReview": { "summary": "s", "at": "2026-12-05T10:00:00Z", "heads": { "app": "old" } } },
            "frozen": { "repos": { "app": {} }, "iceboxed": { "since": "2026-12-03T00:00:00Z", "reason": "frozen" } },
        }});
        let rows = review_rows(&state, 0, &|_| false, &|_, _| Some("aaa".to_owned()));

        assert_eq!(
            rows.iter().map(|row| row.ws.as_str()).collect::<Vec<_>>(),
            ["kept", "live"]
        );
    }
}
