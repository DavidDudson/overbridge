//! The per-workspace reads the TS watch asks of `overbridge watch effect facts`, read straight from the meta dir. Ports
//! `readAgentDetail`, `readAgentAt` (`src/agent-state.ts`), `readTurn` (`src/gauge.ts`), `claimedCache` (`src/top.ts`),
//! `openProposals` (`src/change-proposal-store.ts`) and `pendingCount(readWake(..))` (`src/check-wake.ts`,
//! `src/check-wake-store.ts`). A missing or corrupt file gives the default TS gives. Times are epoch ms as `f64`, as in JS.
//! The `wakesOn` gate (root `check-wake.enabled`) is the caller's.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ob_history::num::js_number;
use ob_proto::state::State;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

/// A running-subagent marker older than this is a leak (`SUBAGENT_MAX_MS`).
const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

/// `AGENT_STATES`.
const AGENT_STATES: [&str; 7] = ["empty", "idle", "busy", "done", "bg", "waiting", "end"];

/// The `Kind` values of `src/change-proposal-classify.ts`.
const KINDS: [&str; 6] = ["rules", "docs", "markdown", "comments", "code", "other"];

/// The `Status` values of `src/change-proposal.ts`.
const STATUSES: [&str; 5] = ["pending", "approved", "denied", "changed", "edited"];

/// The `WakeOutcome` values of `src/check-wake.ts`.
const OUTCOMES: [&str; 6] = [
    "passed",
    "failed",
    "timed out",
    "stalled",
    "not run",
    "lost",
];

/// A recorded state older than this is dropped (`STALE_MS`): `busy` after 10 minutes, `end` never, the rest after a day.
fn stale_ms(state: &str) -> f64 {
    match state {
        "busy" => 600_000.0,
        "end" => f64::INFINITY,
        _ => 86_400_000.0,
    }
}

/// `<meta>/agent/<ws>.json` (`agentStatePath`).
#[must_use]
pub fn agent_state_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.json"))
}

/// `<meta>/agent/<ws>.turn.json` (`turnPath`).
#[must_use]
pub fn turn_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.turn.json"))
}

/// `<meta>/agent/<ws>.sub`: one file per running subagent (`subagentDir`).
fn subagent_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.sub"))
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

/// `<meta>/check-wake/<ws>.json` (`wakePath`).
#[must_use]
pub fn wake_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("check-wake").join(format!("{ws}.json"))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// `numberField`: the field when it is a finite number.
fn num_field(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
}

fn str_field<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

#[expect(
    clippy::ref_option,
    reason = "serde's serialize_with hands the field by reference"
)]
fn js_opt<S: Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(n) => js_number(n, s),
        None => s.serialize_none(),
    }
}

/// The modification time of `path` in epoch ms, as `statSync(..).mtimeMs`.
fn mtime_ms(path: &Path) -> Option<f64> {
    let d = fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?;
    Some(d.as_secs_f64() * 1000.0)
}

/// `runningSubagents`: the markers of `ws` younger than `SUBAGENT_MAX_MS`; a missing dir or unreadable marker counts none.
fn running_subagents(meta: &Path, ws: &str, now: f64) -> usize {
    let Ok(dir) = fs::read_dir(subagent_dir(meta, ws)) else {
        return 0;
    };
    dir.filter_map(Result::ok)
        .filter(|e| mtime_ms(&e.path()).is_some_and(|m| now - m < SUBAGENT_MAX_MS))
        .count()
}

/// `readAgentDetail(ws)?.state`: the recorded state, or none when there is none, it is stale (`busy` stays alive while a
/// subagent runs) or the file is unreadable. `done` reads as `bg` while a subagent or a live background shell exists.
/// `alive` answers for each `bg` pid; a pid that is not a whole number in `1..=u32::MAX` counts as dead (TS would ask
/// `process.kill` about it).
#[must_use]
pub fn agent_state(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> Option<String> {
    let raw = read_json(&agent_state_path(meta, ws))?;
    let obj = raw.as_object()?;
    let known = AGENT_STATES
        .iter()
        .find(|s| str_field(obj, "state") == Some(**s))?;
    let subagents = running_subagents(meta, ws, now);
    let live_bg = obj.get("bg").and_then(Value::as_array).map_or(0, |pids| {
        pids.iter()
            .filter(|p| {
                p.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .is_some_and(alive)
            })
            .count()
    });

    if let Some(at) = num_field(obj, "at")
        && now - at > stale_ms(known)
        && !(*known == "busy" && subagents > 0)
    {
        return None;
    }
    if *known == "done" && (subagents > 0 || live_bg > 0) {
        return Some("bg".to_owned());
    }
    Some((*known).to_owned())
}

/// `readAgentAt(ws)`: the `at` of the agent file however old; none when the file is missing, corrupt or has no finite `at`.
#[must_use]
pub fn agent_at(meta: &Path, ws: &str) -> Option<f64> {
    read_json(&agent_state_path(meta, ws))?
        .as_object()
        .and_then(|o| num_field(o, "at"))
}

/// `readTurn(ws)?.startedAt`: the last prompt's time; none when the turn file is missing, corrupt or has no finite `startedAt`.
#[must_use]
pub fn turn_started_at(meta: &Path, ws: &str) -> Option<f64> {
    read_json(&turn_path(meta, ws))?
        .as_object()
        .and_then(|o| num_field(o, "startedAt"))
}

/// The `agent` fact of one workspace.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFacts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "js_opt")]
    pub at_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "js_opt")]
    pub turn_start_ms: Option<f64>,
}

/// `{ state: readAgentDetail(ws)?.state, atMs: readAgentAt(ws), turnStartMs: readTurn(ws)?.startedAt }`.
#[must_use]
pub fn agent_facts(meta: &Path, ws: &str, now: f64, alive: &dyn Fn(u32) -> bool) -> AgentFacts {
    AgentFacts {
        state: agent_state(meta, ws, now, alive),
        at_ms: agent_at(meta, ws),
        turn_start_ms: turn_started_at(meta, ws),
    }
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
fn is_top_cache(o: &Map<String, Value>) -> bool {
    let opt = |k: &str, ok: fn(&Value) -> bool| o.get(k).is_none_or(ok);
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
        && o.get("links").is_some_and(Value::is_array)
        && o.get("at").is_some_and(Value::is_number)
}

/// `claimedCache(ws)` over the cache file `readTopCache` reads (a missing, unreadable or misshapen one is the empty cache):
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
        .filter(|o| is_top_cache(o))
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
    let moved = claims.iter().any(|(repo, c)| {
        c.branch
            .as_deref()
            .is_some_and(|b| branches.get(repo).and_then(Value::as_str) != Some(b))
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
fn is_proposal(v: &Value) -> bool {
    let Some(p) = v.as_object() else {
        return false;
    };
    let known = |k: &str, set: &[&str]| str_field(p, k).is_some_and(|s| set.contains(&s));

    num_field(p, "id").is_some()
        && str_field(p, "dir").is_some()
        && str_field(p, "file").is_some()
        && known("kind", &KINDS)
        && str_field(p, "why").is_some()
        && str_field(p, "diff").is_some()
        && known("status", &STATUSES)
        && num_field(p, "rev").is_some()
}

/// `openProposals(meta, ws)`: the stored proposals still `pending` or `changed`. A missing file, invalid JSON or a batch
/// whose `v` is not 1 or whose `proposals` is not an array holds none; a proposal that does not parse is skipped.
#[must_use]
pub fn open_proposals(meta: &Path, ws: &str) -> usize {
    let Some(raw) = read_json(&proposals_path(meta, ws)) else {
        return 0;
    };
    let Some(obj) = raw.as_object().filter(|o| num_field(o, "v") == Some(1.0)) else {
        return 0;
    };
    obj.get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |list| {
            list.iter()
                .filter(|p| {
                    is_proposal(p)
                        && p.get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s == "pending" || s == "changed")
                })
                .count()
        })
}

/// `parseResult(v) !== undefined`: `exit`, `tail`, `endedAtMs` and a known `outcome`.
fn is_wake_result(v: Option<&Value>) -> bool {
    let Some(r) = v.and_then(Value::as_object) else {
        return false;
    };
    r.get("exit").is_some_and(Value::is_number)
        && r.get("tail").is_some_and(Value::is_string)
        && r.get("endedAtMs").is_some_and(Value::is_number)
        && str_field(r, "outcome").is_some_and(|o| OUTCOMES.contains(&o))
}

/// `parseEntry(v)` has an entry: `repo`, `command`, `stamp` and `passDir` strings.
fn is_wake_entry(v: &Value) -> bool {
    v.as_object().is_some_and(|e| {
        ["repo", "command", "stamp", "passDir"]
            .iter()
            .all(|k| e.get(*k).is_some_and(Value::is_string))
    })
}

/// `pendingCount(readWake(ws))`: the entries, in the batches that parse, with no parsed result. An entry whose `result` does
/// not parse (an unknown outcome, say) is still pending. A missing or corrupt file, or one without a `batches` array, has none.
#[must_use]
pub fn pending_wakes(meta: &Path, ws: &str) -> usize {
    let Some(raw) = read_json(&wake_path(meta, ws)) else {
        return 0;
    };
    let Some(batches) = raw.get("batches").and_then(Value::as_array) else {
        return 0;
    };
    batches
        .iter()
        .filter_map(Value::as_object)
        .filter(|b| {
            b.get("id").is_some_and(Value::is_string)
                && b.get("createdAtMs").is_some_and(Value::is_number)
        })
        .filter_map(|b| b.get("entries").and_then(Value::as_array))
        .flatten()
        .filter(|e| is_wake_entry(e) && !is_wake_result(e.get("result")))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    const NOW: f64 = 1_000_000_000.0;
    const DAY: f64 = 86_400_000.0;

    fn put(meta: &Path, rel: &str, text: &str) {
        let path = meta.join(rel);
        fs::create_dir_all(path.parent().expect("has a parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    fn state(branches: &[(&str, &str)]) -> State {
        let repos: Map<String, Value> = branches
            .iter()
            .map(|(r, b)| ((*r).to_owned(), json!({ "branch": b })))
            .collect();
        serde_json::from_value(json!({ "version": 1, "workspaces": { "w": { "repos": repos } } }))
            .expect("state")
    }

    fn state_of(meta: &Path, text: &str, now: f64, alive: bool) -> Option<String> {
        put(meta, "agent/w.json", text);
        agent_state(meta, "w", now, &|_| alive)
    }

    #[rstest]
    #[case::fresh_busy(r#"{"state":"busy","at":999999000}"#, true, Some("busy"))]
    #[case::stale_busy(r#"{"state":"busy","at":999000000}"#, true, None)]
    #[case::day_old_idle_kept_at_edge(r#"{"state":"idle","at":913600000}"#, true, Some("idle"))]
    #[case::day_old_idle_stale(r#"{"state":"idle","at":913599999}"#, true, None)]
    #[case::end_never_stale(r#"{"state":"end","at":1}"#, true, Some("end"))]
    #[case::no_at_never_stale(r#"{"state":"waiting"}"#, true, Some("waiting"))]
    #[case::done_with_live_bg(
        r#"{"state":"done","at":999999000,"bg":[42,"x",1.5]}"#,
        true,
        Some("bg")
    )]
    #[case::done_with_dead_bg(r#"{"state":"done","at":999999000,"bg":[42]}"#, false, Some("done"))]
    #[case::done_bg_not_array(r#"{"state":"done","bg":7}"#, true, Some("done"))]
    #[case::stale_done_beats_bg(r#"{"state":"done","at":1,"bg":[42]}"#, true, None)]
    #[case::unknown_state(r#"{"state":"sleeping","at":999999000}"#, true, None)]
    #[case::state_not_string(r#"{"state":3}"#, true, None)]
    #[case::not_an_object(r"[1]", true, None)]
    #[case::corrupt("{nope", true, None)]
    fn agent_state_rules(#[case] text: &str, #[case] alive: bool, #[case] want: Option<&str>) {
        let dir = tempfile::tempdir().expect("tmp");
        assert_eq!(state_of(dir.path(), text, NOW, alive).as_deref(), want);
    }

    #[test]
    fn missing_agent_file_is_none() {
        let dir = tempfile::tempdir().expect("tmp");
        let facts = agent_facts(dir.path(), "w", NOW, &|_| true);
        assert_eq!(
            facts,
            AgentFacts {
                state: None,
                at_ms: None,
                turn_start_ms: None
            }
        );
    }

    #[rstest]
    #[case::fresh(0.0, Some("busy"))]
    #[case::leaked_marker(7.0 * 3_600_000.0, None)]
    fn subagents_keep_busy_alive_and_age_out(#[case] age_ms: f64, #[case] want: Option<&str>) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "agent/w.json", r#"{"state":"busy","at":1}"#);
        put(dir.path(), "agent/w.sub/s1", "");
        let marker = fs::File::options()
            .write(true)
            .open(dir.path().join("agent/w.sub/s1"))
            .expect("open");
        marker
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1000))
            .expect("mtime");
        let now = 1_000_000.0 + age_ms;
        // stale busy (at=1, now far past 10 minutes) survives only while a live marker exists
        let got = agent_state(dir.path(), "w", now, &|_| true);
        assert_eq!(got.as_deref(), want);
    }

    #[test]
    fn done_with_subagent_reads_bg() {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "agent/w.json", r#"{"state":"done"}"#);
        put(dir.path(), "agent/w.sub/s1", "");
        let now = mtime_ms(&dir.path().join("agent/w.sub/s1")).expect("mtime") + 1.0;
        assert_eq!(
            agent_state(dir.path(), "w", now, &|_| false).as_deref(),
            Some("bg")
        );
    }

    #[rstest]
    #[case::old_at_kept(r#"{"state":"idle","at":5}"#, Some(5.0))]
    #[case::at_not_number(r#"{"state":"idle","at":"5"}"#, None)]
    #[case::at_null(r#"{"at":null}"#, None)]
    #[case::unknown_state_still_has_at(r#"{"state":"zzz","at":9.5}"#, Some(9.5))]
    #[case::array("[1]", None)]
    #[case::corrupt("x", None)]
    fn agent_at_is_raw(#[case] text: &str, #[case] want: Option<f64>) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "agent/w.json", text);
        assert_eq!(agent_at(dir.path(), "w"), want);
    }

    #[rstest]
    #[case::started(r#"{"startedAt":123,"endedAt":4}"#, Some(123.0))]
    #[case::string(r#"{"startedAt":"123"}"#, None)]
    #[case::absent(r#"{"endedAt":4}"#, None)]
    #[case::not_object("3", None)]
    #[case::corrupt("{", None)]
    fn turn_start(#[case] text: &str, #[case] want: Option<f64>) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "agent/w.turn.json", text);
        assert_eq!(turn_started_at(dir.path(), "w"), want);
    }

    #[test]
    fn agent_facts_serialize_like_the_ts_object() {
        let facts = AgentFacts {
            state: Some("busy".into()),
            at_ms: Some(12.0),
            turn_start_ms: None,
        };
        assert_eq!(
            serde_json::to_string(&facts).expect("json"),
            r#"{"state":"busy","atMs":12}"#
        );
    }

    const CACHE_OPEN: &str =
        r#"{"links":[],"at":1,"title":"T","prsOpen":true,"branches":{"r":"b"}}"#;
    const CACHE_MERGED: &str = r#"{"links":[],"at":1,"merged":{"r":"abc"},"branches":{"r":"b"}}"#;

    fn cache(open: Option<bool>, merged: Option<&str>, title: Option<&str>) -> CacheFacts {
        let merged = merged.map(|h| Map::from_iter([("r".to_owned(), json!(h))]));
        CacheFacts {
            prs_open: open,
            merged,
            title: title.map(str::to_owned),
        }
    }

    #[rstest]
    #[case::same_branch(CACHE_OPEN, &[("r", "b")], Some(cache(Some(true), None, Some("T"))))]
    #[case::moved_drops_open_keeps_title(CACHE_OPEN, &[("r", "other")], Some(cache(None, None, Some("T"))))]
    #[case::moved_drops_merged(CACHE_MERGED, &[("r", "other")], Some(cache(None, None, None)))]
    #[case::merged_kept(CACHE_MERGED, &[("r", "b")], Some(cache(None, Some("abc"), None)))]
    #[case::new_repo_claim_is_a_move(CACHE_OPEN, &[("r", "b"), ("s", "x")], Some(cache(None, None, Some("T"))))]
    #[case::no_branches_trusted(r#"{"links":[],"at":1,"prsOpen":true}"#, &[("r", "other")], Some(cache(Some(true), None, None)))]
    #[case::neither_flag_trusted(r#"{"links":[],"at":1,"prsOpen":false,"branches":{"r":"b"}}"#, &[("r", "other")], Some(cache(Some(false), None, None)))]
    #[case::branches_value_not_string(r#"{"links":[],"at":1,"prsOpen":true,"branches":{"r":5}}"#, &[("r", "b")], Some(cache(None, None, None)))]
    #[case::bad_field_type_is_empty(r#"{"links":[],"at":1,"prsOpen":"yes","title":"T"}"#, &[("r", "b")], Some(cache(None, None, None)))]
    #[case::null_field_is_wrong(r#"{"links":[],"at":1,"title":null}"#, &[("r", "b")], Some(cache(None, None, None)))]
    #[case::links_missing_is_empty(r#"{"at":1,"title":"T"}"#, &[("r", "b")], Some(cache(None, None, None)))]
    #[case::at_missing_is_empty(r#"{"links":[],"title":"T"}"#, &[("r", "b")], Some(cache(None, None, None)))]
    #[case::corrupt("{", &[("r", "b")], Some(cache(None, None, None)))]
    fn claimed_cache_rules(
        #[case] text: &str,
        #[case] claims: &[(&str, &str)],
        #[case] want: Option<CacheFacts>,
    ) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "top/w.json", text);
        assert_eq!(claimed_cache(dir.path(), &state(claims), "w").ok(), want);
    }

    #[test]
    fn claimed_cache_missing_file_is_empty_even_for_unknown_workspace() {
        let dir = tempfile::tempdir().expect("tmp");
        assert_eq!(
            claimed_cache(dir.path(), &state(&[]), "ghost"),
            Ok(cache(None, None, None))
        );
    }

    #[test]
    fn claimed_cache_unknown_workspace_errors_when_it_must_compare() {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "top/ghost.json", CACHE_OPEN);
        assert_eq!(
            claimed_cache(dir.path(), &state(&[]), "ghost"),
            Err("no workspace 'ghost'".to_owned())
        );
    }

    #[test]
    fn cache_facts_serialize_without_unset_fields() {
        let json = serde_json::to_string(&cache(Some(true), Some("abc"), None)).expect("json");
        assert_eq!(json, r#"{"prsOpen":true,"merged":{"r":"abc"}}"#);
    }

    fn proposal(status: &str) -> Value {
        json!({"id":1,"dir":"/d","file":"f","kind":"docs","why":"w","diff":"d","applied":false,"status":status,"rev":0})
    }

    #[test]
    fn open_proposals_counts_pending_and_changed() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut broken = proposal("pending");
        broken["kind"] = json!("weird");
        let mut no_rev = proposal("pending");
        no_rev.as_object_mut().expect("object").remove("rev");
        let batch = json!({"v":1,"nextId":9,"proposals":[
            proposal("pending"), proposal("changed"), proposal("approved"), proposal("denied"), proposal("edited"), broken, no_rev, 4
        ]});
        put(dir.path(), "propose/w.json", &batch.to_string());
        assert_eq!(open_proposals(dir.path(), "w"), 2);
    }

    #[rstest]
    #[case::wrong_version(r#"{"v":2,"proposals":[]}"#)]
    #[case::no_version(r#"{"proposals":[]}"#)]
    #[case::not_array(r#"{"v":1,"proposals":{}}"#)]
    #[case::corrupt("{")]
    #[case::empty_file("")]
    fn open_proposals_default_is_zero(#[case] text: &str) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "propose/w.json", text);
        assert_eq!(open_proposals(dir.path(), "w"), 0);
        assert_eq!(open_proposals(dir.path(), "missing"), 0);
    }

    fn entry(result: Option<Value>) -> Value {
        let mut e = json!({"repo":"r","command":"c","stamp":"s","passDir":"p"});
        if let Some(r) = result {
            e["result"] = r;
        }
        e
    }

    #[test]
    fn pending_wakes_counts_entries_without_a_parsed_result() {
        let dir = tempfile::tempdir().expect("tmp");
        let done = json!({"exit":0,"outcome":"passed","tail":"","endedAtMs":5});
        let odd_outcome = json!({"exit":0,"outcome":"maybe","tail":"","endedAtMs":5});
        let mut bad_entry = entry(None);
        bad_entry["stamp"] = json!(1);
        let wake = json!({"batches":[
            {"id":"a","createdAtMs":1,"entries":[entry(None), entry(Some(done.clone())), entry(Some(odd_outcome)), bad_entry]},
            {"id":"b","createdAtMs":2,"entries":[entry(None), entry(Some(done))]},
            {"id":"c","entries":[entry(None)]},
            {"id":"d","createdAtMs":3,"entries":"x"},
            "junk"
        ]});
        put(dir.path(), "check-wake/w.json", &wake.to_string());
        assert_eq!(pending_wakes(dir.path(), "w"), 3);
    }

    #[rstest]
    #[case::no_batches("{}")]
    #[case::batches_not_array(r#"{"batches":1}"#)]
    #[case::array("[]")]
    #[case::corrupt("{")]
    fn pending_wakes_default_is_zero(#[case] text: &str) {
        let dir = tempfile::tempdir().expect("tmp");
        put(dir.path(), "check-wake/w.json", text);
        assert_eq!(pending_wakes(dir.path(), "w"), 0);
        assert_eq!(pending_wakes(dir.path(), "missing"), 0);
    }

    #[test]
    fn stale_ms_table() {
        assert_eq!(
            (stale_ms("busy"), stale_ms("idle"), stale_ms("end")),
            (600_000.0, DAY, f64::INFINITY)
        );
    }
}
