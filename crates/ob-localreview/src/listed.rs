//! Whether the Local review tab lists a workspace, and why not. The terminal tab, the GUI list and the agent tools share this rule.

use std::collections::BTreeMap;

use ob_proto::gui::{ReviewRow, Risk};
use ob_proto::state::{Standing, record_standing, review_approved};
use ob_proto::state_view::{Claim, Record, StateError};
use serde::Deserialize;
use serde_json::Value;

/// A removal with no pid counts as running this long.
const REMOVING_GRACE_MS: u64 = 30_000;
const LOCAL_REVIEW: &str = "local review";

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
    heads: BTreeMap<String, String>,
    #[serde(default)]
    risks: Vec<Risk>,
}

/// Why a workspace is not listed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unlisted {
    #[error("its record in state.json is unreadable: {0}")]
    Unreadable(String),
    #[error("it has no local-review mark. Run local_review_ready")]
    NoMark,
    #[error("it is {0}. Thaw it")]
    Iceboxed(String),
    #[error("it is being removed")]
    Removing,
    #[error("its mark names no commit. Run local_review_ready again")]
    NoHeads,
    #[error("the mark names {0}, which it no longer claims. Run local_review_ready again")]
    Released(String),
    #[error("{0} has a PR. Push to the PR")]
    HasPr(String),
    #[error("the HEAD of {0} cannot be read. Check its worktree")]
    HeadUnreadable(String),
    #[error(
        "{repo} moved from {marked:.7} to {head:.7} after the mark. Run local_review_ready again"
    )]
    HeadMoved {
        repo: String,
        marked: Box<str>,
        head: Box<str>,
    },
    #[error("its local review was approved. Ship it with the ship-pr skill")]
    Approved,
}

/// What a listing reads besides `state.json`.
#[derive(Clone, Copy)]
pub struct Probe<'a> {
    pub now_ms: u64,
    pub alive: &'a dyn Fn(u32) -> bool,
    /// `head_of(ws, repo)` is the commit a worktree is at.
    pub head_of: &'a dyn Fn(&str, &str) -> Option<String>,
    /// `items_of(armada)` is its items, true for a stalled one.
    pub items_of: &'a dyn Fn(&str) -> Option<BTreeMap<String, bool>>,
}

impl std::fmt::Debug for Probe<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Probe").finish_non_exhaustive()
    }
}

fn is_removing(removing: &RemovingIn, probe: Probe<'_>) -> bool {
    if let Some(pid) = removing.pid {
        return u32::try_from(pid).is_ok_and(probe.alive);
    }

    ob_time::parse_utc(&removing.since)
        .is_some_and(|since| probe.now_ms.saturating_sub(since) < REMOVING_GRACE_MS)
}

/// Every repo the mark names is claimed, has no PR and is still at the marked commit.
fn mark_holds(
    ws: &str,
    mark: &MarkIn,
    claims: &[Claim<'_>],
    probe: Probe<'_>,
) -> Result<(), Unlisted> {
    if mark.heads.is_empty() {
        return Err(Unlisted::NoHeads);
    }

    mark.heads.iter().try_for_each(|(repo, marked)| {
        let claim = claims
            .iter()
            .find(|claim| claim.repo() == repo)
            .ok_or_else(|| Unlisted::Released(repo.clone()))?;

        if claim.pr().map_err(|fault| unreadable(&fault))?.is_some() {
            return Err(Unlisted::HasPr(repo.clone()));
        }

        match (probe.head_of)(ws, repo) {
            None => Err(Unlisted::HeadUnreadable(repo.clone())),
            Some(head) if head != *marked => Err(Unlisted::HeadMoved {
                repo: repo.clone(),
                marked: marked.as_str().into(),
                head: head.into(),
            }),
            Some(_) => Ok(()),
        }
    })
}

fn unreadable(fault: &StateError) -> Unlisted {
    Unlisted::Unreadable(
        fault
            .to_string()
            .trim_start_matches("state.json: ")
            .to_owned(),
    )
}

/// The row of `record`, one of `state`'s workspaces. A workspace iceboxed for local review stays listed.
///
/// # Errors
///
/// The reason the list leaves the workspace out.
pub fn review_row(
    state: &Value,
    record: Record<'_>,
    probe: Probe<'_>,
) -> Result<ReviewRow, Unlisted> {
    let ws = record.name();
    let item = WorkspaceIn::deserialize(&Value::Object(record.fields().clone()))
        .map_err(|fault| Unlisted::Unreadable(fault.to_string()))?;
    let claimed = record.claims().map_err(|fault| unreadable(&fault))?;
    let iceboxed = item
        .iceboxed
        .as_ref()
        .is_some_and(|ice| ice.reason.as_deref() == Some(LOCAL_REVIEW));

    if !iceboxed {
        let mark = item.local_review.as_ref().ok_or(Unlisted::NoMark)?;

        if let Some(ice) = &item.iceboxed {
            let held = record_standing(record.fields(), probe.items_of)
                .unwrap_or(Standing::Iceboxed)
                .phrase();
            let reason = ice.reason.as_deref().unwrap_or("no reason");

            return Err(Unlisted::Iceboxed(if reason == held {
                held.to_owned()
            } else {
                format!("{held} ({reason})")
            }));
        }

        if item
            .removing
            .as_ref()
            .is_some_and(|run| is_removing(run, probe))
        {
            return Err(Unlisted::Removing);
        }
        mark_holds(ws, mark, &claimed, probe)?;
    }

    let since = if iceboxed {
        item.iceboxed.and_then(|ice| ice.since)
    } else {
        item.local_review.as_ref().map(|mark| mark.at.clone())
    }
    .unwrap_or_default();

    if review_approved(state, ws, Some(&since)) {
        return Err(Unlisted::Approved);
    }
    let claims = claimed
        .iter()
        .map(|claim| {
            let branch = claim.branch().map_err(|fault| unreadable(&fault))?;

            Ok(format!("{}:{}", claim.repo(), branch.unwrap_or("?")))
        })
        .collect::<Result<_, Unlisted>>()?;
    let mark = item.local_review;

    Ok(ReviewRow {
        ws: ws.to_owned(),
        summary: mark.as_ref().map_or_default(|read| read.summary.clone()),
        since,
        claims,
        iceboxed,
        risks: mark.map_or_default(|read| read.risks),
    })
}

#[cfg(test)]
mod tests {
    use ob_proto::state_view::Workspaces;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    /// `review_row` of `record` as workspace `w` of `state`.
    fn dropped(state: &Value, record: &Value, probe: Probe<'_>) -> Option<Unlisted> {
        let listed = json!({ "workspaces": { "w": record } });
        let record = only(&listed);

        review_row(state, record, probe).err()
    }

    fn only(listed: &Value) -> Record<'_> {
        Workspaces::of(listed)
            .expect("state")
            .find("w")
            .expect("record")
    }

    fn moved() -> Unlisted {
        Unlisted::HeadMoved {
            repo: "app".to_owned(),
            marked: "aaa".into(),
            head: "bbb".into(),
        }
    }

    #[test]
    fn each_dropped_workspace_names_its_reason() {
        let mark = json!({ "at": "t1", "heads": { "app": "aaa" } });
        let claimed = json!({ "app": { "branch": "feat/a" } });
        let cases = [
            (json!({ "repos": claimed }), "aaa", Some(Unlisted::NoMark)),
            (
                json!({ "repos": claimed, "localReview": mark }),
                "aaa",
                None,
            ),
            (
                json!({ "repos": claimed, "localReview": mark, "iceboxed": { "since": "t0", "reason": "paused" } }),
                "aaa",
                Some(Unlisted::Iceboxed("paused".to_owned())),
            ),
            (
                json!({ "repos": claimed, "localReview": mark, "removing": { "since": "1970-01-01T00:00:00Z" } }),
                "aaa",
                Some(Unlisted::Removing),
            ),
            (
                json!({ "repos": claimed, "localReview": { "heads": {} } }),
                "aaa",
                Some(Unlisted::NoHeads),
            ),
            (
                json!({ "repos": {}, "localReview": mark }),
                "aaa",
                Some(Unlisted::Released("app".to_owned())),
            ),
            (
                json!({ "repos": { "app": { "pr": 3 } }, "localReview": mark }),
                "aaa",
                Some(Unlisted::HasPr("app".to_owned())),
            ),
            (
                json!({ "repos": claimed, "localReview": mark }),
                "",
                Some(Unlisted::HeadUnreadable("app".to_owned())),
            ),
            (
                json!({ "repos": claimed, "localReview": mark }),
                "bbb",
                Some(moved()),
            ),
            (
                json!({ "repos": claimed, "localReview": { "at": "approved", "heads": { "app": "aaa" } } }),
                "aaa",
                Some(Unlisted::Approved),
            ),
        ];
        let state = json!({ "reviewApproved": { "w": "approved" } });

        for (record, head, expected) in cases {
            let found = dropped(
                &state,
                &record,
                Probe {
                    now_ms: 0,
                    alive: &|_| false,
                    head_of: &|_, _| Some(head.to_owned()).filter(|sha| !sha.is_empty()),
                    items_of: &|_| None,
                },
            );

            assert_eq!(found, expected, "{record}");
        }
    }

    #[test]
    fn a_workspace_on_a_stalled_armada_item_is_refused_as_iceboxed() {
        let record = json!({
            "localReview": {"at": "t", "heads": {"app": "aaa"}},
            "iceboxed": {"since": "t", "reason": "blocked",
                "blocked": {"armada": "night", "onItem": "app#7"}},
        });

        let found = dropped(
            &json!({}),
            &record,
            Probe {
                now_ms: 0,
                alive: &|_| false,
                head_of: &|_, _| None,
                items_of: &|_| Some(BTreeMap::from([("app#7".to_owned(), true)])),
            },
        );

        assert_eq!(
            found,
            Some(Unlisted::Iceboxed("iceboxed (blocked)".to_owned()))
        );
    }

    #[test]
    fn a_record_the_list_cannot_parse_is_named_unreadable() {
        let found = dropped(
            &json!({}),
            &json!({ "removing": {} }),
            Probe {
                now_ms: 0,
                alive: &|_| false,
                head_of: &|_, _| None,
                items_of: &|_| None,
            },
        );

        assert_eq!(
            found.map(|reason| reason.to_string()),
            Some("its record in state.json is unreadable: missing field `since`".to_owned())
        );
    }

    #[test]
    fn a_moved_head_reads_as_short_commits() {
        assert_eq!(
            Unlisted::HeadMoved {
                repo: "app".to_owned(),
                marked: "1234567890".into(),
                head: "abcdefabcd".into(),
            }
            .to_string(),
            "app moved from 1234567 to abcdefa after the mark. Run local_review_ready again"
        );
    }
}
