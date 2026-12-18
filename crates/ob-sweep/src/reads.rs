//! What the sweep and the watch read of one workspace from the meta dir.
//!
//! The turn receipt, the top cache (`claimedCache` of `src/top.ts`) and the stored proposals (`openProposals` of
//! `src/change-proposal-store.ts`). A missing or corrupt file gives the default TS gives.

use std::fs;
use std::path::{Path, PathBuf};

use ob_proto::state::State;
use serde::Serialize;
use serde_json::{Map, Value};

/// The `Kind` values of `src/change-proposal-classify.ts`.
const KINDS: [&str; 6] = ["rules", "docs", "markdown", "comments", "code", "other"];

/// The `Status` values of `src/change-proposal.ts`.
const STATUSES: [&str; 5] = ["pending", "approved", "denied", "changed", "edited"];

/// `<meta>/agent/<ws>.turn.json` (`turnPath`).
#[must_use]
pub fn turn_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.turn.json"))
}

/// `<meta>/top/<ws>.json` (`cacheFile` of `src/top.ts`).
#[must_use]
pub fn top_cache_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("top").join(format!("{ws}.json"))
}

/// `<meta>/propose/<ws>.json` (`batchPath`).
#[must_use]
pub fn proposals_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("propose").join(format!("{ws}.json"))
}

#[must_use]
pub fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// `numberField`: the field when it is a finite number.
pub fn num_field(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
}

pub fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

/// `readTurn(ws)?.edits`: the edits of the last turn; none when the turn file is missing, corrupt or has no finite `edits`.
#[must_use]
pub fn turn_edits(meta: &Path, ws: &str) -> Option<f64> {
    read_json(&turn_path(meta, ws))?
        .as_object()
        .and_then(|opts| num_field(opts, "edits"))
}

/// The `cache` fact of one workspace: `{ prsOpen, merged, title }` of `claimedCache(ws)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prs_open: Option<bool>,
    /// Each repo's PR head commit once every claimed PR merged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `topCacheFault(raw) === undefined`: an object whose optional fields have the right type, with `links` an array and `at` a number.
fn is_top_cache(opts: &Map<String, Value>) -> bool {
    let opt = |kind: &str, ok: fn(&Value) -> bool| opts.get(kind).is_none_or(ok);
    opt("headline", Value::is_string)
        && opt("title", Value::is_string)
        && opt("message", Value::is_string)
        && opt("prsOpen", Value::is_boolean)
        && opt("draftOnly", Value::is_boolean)
        && opt("prActiveAt", Value::is_number)
        && opt("merged", Value::is_object)
        && opt("restCheckedAt", Value::is_number)
        && opt("branches", Value::is_object)
        && opt("buttons", Value::is_object)
        && opt("priority", Value::is_string)
        && opt("priorityIcon", Value::is_string)
        && opt("buttonRuns", Value::is_object)
        && opts.get("links").is_some_and(Value::is_array)
        && opts.get("at").is_some_and(Value::is_number)
}

/// `claimedCache(ws)` over the cache file `readTopCache` reads.
///
/// A missing, unreadable or misshapen file is the empty cache:
/// `merged` and `prsOpen` are dropped once a claim in `state` moved off the branch the cache was built for. A cache with no
/// `branches`, or with neither, is trusted. Errors, as `getWorkspace` does, when that check needs `ws` and `state` has no such workspace.
///
/// # Errors
/// `no workspace '<ws>'`.
pub fn claimed_cache(meta: &Path, state: &State, ws: &str) -> Result<CacheFacts, String> {
    let raw = read_json(&top_cache_path(meta, ws));
    let Some(obj) = raw
        .as_ref()
        .and_then(Value::as_object)
        .filter(|opts| is_top_cache(opts))
    else {
        return Ok(CacheFacts {
            prs_open: None,
            merged: None,
            title: None,
        });
    };
    let facts = CacheFacts {
        prs_open: obj.get("prsOpen").and_then(Value::as_bool),
        merged: obj.get("merged").and_then(Value::as_object).cloned(),
        title: str_field(obj, "title").map(str::to_owned),
    };
    let Some(branches) = obj.get("branches").and_then(Value::as_object) else {
        return Ok(facts);
    };
    if facts.merged.is_none() && facts.prs_open != Some(true) {
        return Ok(facts);
    }
    let claims = &state
        .workspaces
        .get(ws)
        .ok_or_else(|| format!("no workspace '{ws}'"))?
        .repos;
    let moved = claims.iter().any(|(repo, ch)| {
        ch.branch
            .as_deref()
            .is_some_and(|second| branches.get(repo).and_then(Value::as_str) != Some(second))
    });

    Ok(if moved {
        CacheFacts {
            prs_open: None,
            merged: None,
            ..facts
        }
    } else {
        facts
    })
}

/// `proposalOf(v) !== undefined`: every field present with the right type, `kind` and `status` known.
fn is_proposal(value: &Value) -> bool {
    let Some(pred) = value.as_object() else {
        return false;
    };
    let known =
        |kind: &str, set: &[&str]| str_field(pred, kind).is_some_and(|name| set.contains(&name));

    num_field(pred, "id").is_some()
        && str_field(pred, "dir").is_some()
        && str_field(pred, "file").is_some()
        && known("kind", &KINDS)
        && str_field(pred, "why").is_some()
        && str_field(pred, "diff").is_some()
        && known("status", &STATUSES)
        && num_field(pred, "rev").is_some()
}

/// `openProposals(meta, ws)`: the stored proposals still `pending` or `changed`.
///
/// A missing file, invalid JSON or a batch
/// whose `v` is not 1 or whose `proposals` is not an array holds none; a proposal that does not parse is skipped.
#[must_use]
pub fn open_proposals(meta: &Path, ws: &str) -> usize {
    let Some(raw) = read_json(&proposals_path(meta, ws)) else {
        return 0;
    };
    let Some(obj) = raw
        .as_object()
        .filter(|opts| num_field(opts, "v") == Some(1.0))
    else {
        return 0;
    };
    obj.get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |list| {
            list.iter()
                .filter(|pred| {
                    is_proposal(pred)
                        && pred
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|name| name == "pending" || name == "changed")
                })
                .count()
        })
}
