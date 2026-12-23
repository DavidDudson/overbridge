//! `GET /view/stats` and `GET /view/review` answered in obd.
//!
//! `stats` is the idle claims of `<meta>/perf.json` (rebuilt by `ob_history_native::refresh_perf` when it is missing or older than
//! `PERF_MAX_AGE_MS`, as `loadPerf` does) with the findings statistics of `ob_findings`. `review` lists the workspaces whose
//! local-review mark still holds, newest first.

use std::cmp::Ordering;
use std::path::Path;
use std::time::SystemTime;

use ob_cli::natural::{compare, judgeable};
use ob_git::GitRead as _;
use ob_proto::gui::{FindingsStats, IdleWorkspace, Review, ReviewRow, Risk, Stats};
use ob_stacks::worktree_path;
use serde::Deserialize;
use serde_json::Value;

use crate::files::pid_alive;

/// A pane trusts `perf.json` this young (`PERF_CACHE_MAX_AGE_MS`).
const PERF_MAX_AGE_MS: u64 = 30_000;
/// `REMOVING_GRACE_MS`: a removal with no pid counts as running this long.
const REMOVING_GRACE_MS: u64 = 30_000;
/// The days the stats cover: all of them, as `findingsView(0)` reads.
const ALL_DAYS: &str = "36500";
/// `perf.idle-days` when `perf.json` names none.
const DEFAULT_IDLE_DAYS: u64 = 7;
/// The reason of an icebox kept for the local review.
const LOCAL_REVIEW: &str = "local review";

/// What a view reader could not build.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unreadable(pub(crate) String);

#[derive(Deserialize)]
struct PerfIn {
    at: Option<u64>,
    #[serde(rename = "idleDays")]
    idle_days: Option<u64>,
    #[serde(default)]
    idle: Vec<IdleWorkspace>,
}

fn perf_at(meta: &Path, now_ms: u64) -> Option<PerfIn> {
    let text = std::fs::read_to_string(meta.join("perf.json")).ok()?;
    let perf: PerfIn = serde_json::from_str(&text).ok()?;

    perf.at
        .filter(|at| now_ms.saturating_sub(*at) <= PERF_MAX_AGE_MS)
        .map(|_| perf)
}

/// The `stats` model.
pub(crate) fn stats(meta: &Path, now_ms: u64) -> Result<Value, Unreadable> {
    let perf = perf_at(meta, now_ms).or_else(|| {
        // a rebuild the port declines leaves what is there, as an unreadable cache leaves `loadPerf` computing nothing here
        ob_history_native::refresh_perf(meta)
            .inspect_err(|why| tracing::warn!(error = %why, "could not rebuild perf.json"))
            .ok()?;
        perf_at(meta, u64::MAX / 2)
    });
    let findings = findings(meta, now_ms)?;
    let model = Stats {
        at: perf.as_ref().and_then(|read| read.at).unwrap_or(now_ms),
        idle_days: perf
            .as_ref()
            .and_then(|read| read.idle_days)
            .unwrap_or(DEFAULT_IDLE_DAYS),
        idle: perf.map_or_default(|read| read.idle),
        findings,
    };

    serde_json::to_value(model).map_err(|err| Unreadable(err.to_string()))
}

fn findings(meta: &Path, now_ms: u64) -> Result<FindingsStats, Unreadable> {
    let argv: Vec<String> = ["findings", "stats", "--days", ALL_DAYS, "--json"]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    let env = ob_findings::Env {
        meta,
        name: None,
        now_ms,
    };
    let reply = ob_findings::run(&argv, &env)
        .ok_or_else(|| Unreadable("findings stats is not served".to_owned()))?;

    if reply.code != 0 {
        return Err(Unreadable(reply.stderr.trim().to_owned()));
    }

    serde_json::from_str(&reply.stdout).map_err(|err| Unreadable(format!("findings stats: {err}")))
}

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

/// `isRemoving`: a removal is running while its pid lives, or with no pid for `REMOVING_GRACE_MS` after it began.
fn is_removing(removing: &RemovingIn, now_ms: u64, alive: &dyn Fn(u32) -> bool) -> bool {
    if let Some(pid) = removing.pid {
        return u32::try_from(pid).is_ok_and(alive);
    }

    ob_gh::parse_utc(&removing.since)
        .is_some_and(|since| now_ms.saturating_sub(since) < REMOVING_GRACE_MS)
}

/// `awaitsLocalReview`: the mark names heads, and every repo it names is still at that commit with no PR.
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

/// `localReviewRows` over `state`, with `head_of(ws, repo)` the commit a worktree is at.
fn review_rows(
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

    rows.sort_by(order);

    rows
}

fn epoch_ms(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

/// The `review` model.
pub(crate) fn review(meta: &Path, now: SystemTime) -> Result<Value, Unreadable> {
    let text = std::fs::read_to_string(meta.join("state.json"))
        .map_err(|err| Unreadable(format!("state.json: {err}")))?;
    let state: Value =
        serde_json::from_str(&text).map_err(|err| Unreadable(format!("state.json: {err}")))?;
    let root = meta.parent().unwrap_or(meta);
    let git = ob_git::Git::default();
    let approved = state
        .get("reviewApproved")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut rows = review_rows(&state, epoch_ms(now), &pid_alive, &|ws, repo| {
        git.head_sha(&worktree_path(root, ws, repo))
    });

    rows.retain(|row| approved.get(&row.ws).and_then(Value::as_str) != Some(row.since.as_str()));

    serde_json::to_value(Review { rows }).map_err(|err| Unreadable(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000_000;

    fn state() -> Value {
        json!({ "version": 1, "workspaces": {
            "ws-10": { "repos": { "app": { "branch": "feat/a" }, "lib": {} },
                "localReview": { "summary": "ready", "at": "2026-12-01T10:00:00Z", "heads": { "app": "aaa" },
                    "risks": [{ "repo": "app", "file": "a.ts", "lines": [1, 4], "why": "wide" }] } },
            "ws-9": { "repos": { "app": { "branch": "feat/b" } },
                "localReview": { "summary": "ok", "at": "2026-12-01T10:00:00Z", "heads": { "app": "aaa" } } },
            "moved": { "repos": { "app": { "branch": "x" } },
                "localReview": { "summary": "s", "at": "2026-12-05T10:00:00Z", "heads": { "app": "old" } } },
            "has-pr": { "repos": { "app": { "branch": "x", "pr": 7 } },
                "localReview": { "summary": "s", "at": "2026-12-05T10:00:00Z", "heads": { "app": "aaa" } } },
            "frozen": { "repos": { "app": { "branch": "x" } }, "iceboxed": { "since": "2026-12-03T00:00:00Z", "reason": "frozen" },
                "localReview": { "summary": "s", "at": "2026-12-05T10:00:00Z", "heads": { "app": "aaa" } } },
            "kept": { "repos": { "app": { "branch": "k" } }, "iceboxed": { "since": "2026-12-09T00:00:00Z", "reason": "local review" },
                "localReview": { "summary": "held", "at": "2026-12-02T00:00:00Z", "heads": { "app": "zzz" } } },
            "going": { "repos": { "app": { "branch": "x" } }, "removing": { "since": "2026-12-01T00:00:00Z", "pid": 5 },
                "localReview": { "summary": "s", "at": "2026-12-05T10:00:00Z", "heads": { "app": "aaa" } } },
            "plain": { "repos": { "app": { "branch": "x" } } }
        }})
    }

    fn rows(alive: bool) -> Vec<(String, String, String, Vec<String>, bool)> {
        review_rows(&state(), NOW, &|_| alive, &|_, _| Some("aaa".to_owned()))
            .into_iter()
            .map(|row| (row.ws, row.summary, row.since, row.claims, row.iceboxed))
            .collect()
    }

    fn row(
        ws: &str,
        summary: &str,
        since: &str,
        claims: &[&str],
        iceboxed: bool,
    ) -> (String, String, String, Vec<String>, bool) {
        (
            ws.to_owned(),
            summary.to_owned(),
            since.to_owned(),
            claims.iter().map(|claim| (*claim).to_owned()).collect(),
            iceboxed,
        )
    }

    #[test]
    fn live_marks_and_local_review_iceboxes_list_newest_first_then_by_natural_name() {
        assert_eq!(
            rows(false),
            vec![
                row("kept", "held", "2026-12-09T00:00:00Z", &["app:k"], true),
                row("going", "s", "2026-12-05T10:00:00Z", &["app:x"], false),
                row("ws-9", "ok", "2026-12-01T10:00:00Z", &["app:feat/b"], false),
                row(
                    "ws-10",
                    "ready",
                    "2026-12-01T10:00:00Z",
                    &["app:feat/a", "lib:?"],
                    false
                ),
            ]
        );
    }

    #[test]
    fn a_removal_with_a_live_pid_hides_the_workspace() {
        let names: Vec<String> = rows(true).into_iter().map(|read| read.0).collect();

        assert_eq!(names, ["kept", "ws-9", "ws-10"]);
    }

    #[test]
    fn a_risk_keeps_its_lines() {
        let found = review_rows(&state(), NOW, &|_| false, &|_, _| Some("aaa".to_owned()));
        let risks: Vec<_> = found
            .iter()
            .find(|read| read.ws == "ws-10")
            .map_or_default(|read| read.risks.clone());

        assert_eq!(
            risks,
            vec![Risk {
                repo: "app".into(),
                file: "a.ts".into(),
                lines: Some((1, 4)),
                why: "wide".into()
            }]
        );
    }

    #[test]
    fn stats_reads_idle_from_a_young_perf_file_and_findings_from_the_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join(".overbridge");

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("perf.json"),
            json!({ "at": NOW - 1_000, "idleDays": 3, "idle": [{ "ws": "old", "idleDays": 9, "lastTurnAt": 5 }], "windows": {} }).to_string(),
        )
        .expect("perf");
        let model = stats(&meta, NOW).expect("stats");

        assert_eq!(
            (
                model["at"].clone(),
                model["idleDays"].clone(),
                model["idle"].clone(),
                model["findings"]["total"].clone()
            ),
            (
                json!(NOW - 1_000),
                json!(3),
                json!([{ "ws": "old", "idleDays": 9 }]),
                json!(0)
            )
        );
    }
}
