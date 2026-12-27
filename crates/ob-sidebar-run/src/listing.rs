//! Which workspaces the list shows, and where.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ob_proto::state::{State, review_approved};
use ob_sidebar::Record;
use ob_time::parse_utc;
use ob_watch::watched_workspaces;
use serde_json::Value;

/// How long a removal with no worker pid counts as in flight.
const REMOVING_GRACE_MS: u64 = 30_000;

type Alive<'a> = dyn Fn(u64) -> bool + 'a;
/// HEAD commit from a worktree's git files.
type HeadOf<'a> = dyn Fn(&Path) -> Option<String> + 'a;
/// Branches of the stack holding a repo's branch.
type Layers<'a> = dyn Fn(&str, &str) -> Vec<String> + 'a;
/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> u64 + 'a;

pub struct Inputs<'a> {
    pub now_ms: Box<Clock<'a>>,
    pub alive: Box<Alive<'a>>,
    pub head_of: Box<HeadOf<'a>>,
    pub layers: Box<Layers<'a>>,
}

impl std::fmt::Debug for Inputs<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Inputs").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Listing<'a> {
    root: PathBuf,
    inputs: Inputs<'a>,
}

impl<'a> Listing<'a> {
    /// Each workspace is a folder of its name under `root`.
    #[must_use]
    pub const fn new(root: PathBuf, inputs: Inputs<'a>) -> Self {
        Self { root, inputs }
    }

    fn is_removing(&self, record: &Value) -> bool {
        let Some(removing) = record.get("removing").and_then(Value::as_object) else {
            return false;
        };

        removing.get("pid").and_then(Value::as_u64).map_or_else(
            || {
                let since = removing
                    .get("since")
                    .and_then(Value::as_str)
                    .and_then(parse_utc);

                since.is_some_and(|started| {
                    (self.inputs.now_ms)().saturating_sub(started) < REMOVING_GRACE_MS
                })
            },
            |pid| (self.inputs.alive)(pid),
        )
    }

    /// True while each repo the local-review mark names is at its commit with no PR.
    fn awaits_local_review(&self, ws: &str, record: &Value) -> bool {
        let Some(heads) = record
            .get("localReview")
            .and_then(|mark| mark.get("heads"))
            .and_then(Value::as_object)
        else {
            return false;
        };
        let repos = record.get("repos").and_then(Value::as_object);

        !heads.is_empty()
            && heads.iter().all(|(repo, sha)| {
                let unclaimed_pr = repos
                    .and_then(|found| found.get(repo))
                    .is_some_and(|claim| claim.get("pr").is_none_or(Value::is_null));
                let at = (self.inputs.head_of)(&self.root.join(ws).join(repo));

                unclaimed_pr && at.is_some_and(|found| sha.as_str() == Some(found.as_str()))
            })
    }

    /// Hidden while iceboxed or being removed; flags review environments and pending local reviews.
    #[must_use]
    pub fn records(&self, state: &Value) -> Vec<Record> {
        let Some(all) = state.get("workspaces").and_then(Value::as_object) else {
            return Vec::new();
        };

        all.iter()
            .map(|(ws, record)| Record {
                ws: ws.clone(),
                hidden: record.get("iceboxed").is_some_and(|iced| !iced.is_null())
                    || self.is_removing(record),
                review: record.get("review").is_some_and(|review| !review.is_null()),
                local_review: self.awaits_local_review(ws, record)
                    && !review_approved(
                        state,
                        ws,
                        record.pointer("/localReview/at").and_then(Value::as_str),
                    ),
            })
            .collect()
    }

    /// Watched workspaces still holding their branch; empty when watch entries cannot be read.
    #[must_use]
    pub fn watched(&self, state: &Value) -> HashSet<String> {
        serde_json::from_value::<State>(state.clone()).map_or_default(|typed| {
            watched_workspaces(&typed, &|repo, branch| (self.inputs.layers)(repo, branch))
                .into_iter()
                .collect()
        })
    }
}
