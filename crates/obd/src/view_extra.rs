//! `GET /view/stats` and `GET /view/review` answered in obd.
//!
//! `stats` is the idle claims of `<meta>/perf.json` (rebuilt by `ob_history_native::refresh_perf`
//! when missing or older than `PERF_MAX_AGE_MS`) with the findings statistics of `ob_findings`.
//! `review` lists the workspaces whose local-review mark still holds, newest first.

use ob_proto::state_view::{StateError, Workspaces};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use ob_git::GitRead as _;
use ob_localreview::{Probe, review_row};
use ob_proto::gui::{FindingsStats, IdleWorkspace, Review, ReviewRow, Stats};
use ob_stacks::worktree_path;
use ob_state::natural::{compare, judgeable};
use serde::Deserialize;
use serde_json::Value;

use ob_fs::liveness::pid_alive;

/// A pane trusts `perf.json` this young.
pub(crate) const PERF_MAX_AGE_MS: u64 = 30_000;
/// Long enough to cover all days of findings.
const ALL_DAYS: &str = "36500";
/// Used when `perf.json` names no `perf.idle-days`.
const DEFAULT_IDLE_DAYS: u64 = 7;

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

pub(crate) fn stats(meta: &Path, now_ms: u64, text: &str) -> Result<Value, Unreadable> {
    let perf: Option<PerfIn> = serde_json::from_str(text).ok();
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

fn order(left: &ReviewRow, right: &ReviewRow) -> Ordering {
    right.since.cmp(&left.since).then_with(|| {
        if judgeable(&left.ws) && judgeable(&right.ws) {
            compare(&left.ws, &right.ws)
        } else {
            left.ws.cmp(&right.ws)
        }
    })
}

/// `head_of(ws, repo)` is the commit a worktree is at.
fn review_rows(
    state: &Value,
    now_ms: u64,
    alive: &dyn Fn(u32) -> bool,
    head_of: &dyn Fn(&str, &str) -> Option<String>,
    items_of: &dyn Fn(&str) -> Option<BTreeMap<String, bool>>,
) -> Result<Vec<ReviewRow>, StateError> {
    let workspaces = Workspaces::of(state)?;
    workspaces.check()?;
    let probe = Probe {
        now_ms,
        alive,
        head_of,
        items_of,
    };
    let mut rows: Vec<ReviewRow> = workspaces
        .all()?
        .into_iter()
        .filter_map(|record| review_row(state, record, probe).ok())
        .collect();

    rows.sort_by(order);

    Ok(rows)
}

fn epoch_ms(now: SystemTime) -> u64 {
    now.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

pub(crate) fn review(meta: &Path, now: SystemTime) -> Result<Value, Unreadable> {
    let damaged = |err: StateError| Unreadable(err.to_string());
    let state = crate::state_read::value(meta)
        .map_err(damaged)?
        .ok_or_else(|| Unreadable("there is no state.json".to_owned()))?;
    let root = meta.parent().unwrap_or(meta);
    let git = ob_git::Git::default();
    let rows = review_rows(
        &state,
        epoch_ms(now),
        &pid_alive,
        &|ws, repo| git.head_sha(&worktree_path(root, ws, repo)),
        &|armada| ob_fs::armada_items(meta, armada),
    )
    .map_err(damaged)?;

    serde_json::to_value(Review { rows }).map_err(|err| Unreadable(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_proto::gui::Risk;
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
        review_rows(
            &state(),
            NOW,
            &|_| alive,
            &|_, _| Some("aaa".to_owned()),
            &|_| None,
        )
        .expect("rows")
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
    fn a_damaged_record_is_an_error_not_a_missing_row() {
        let found = review_rows(
            &json!({ "workspaces": { "w1": { "repos": [] } } }),
            NOW,
            &|_| false,
            &|_, _| None,
            &|_| None,
        );

        assert_eq!(
            found.err().map(|error| error.to_string()),
            Some("state.json: workspaces.w1.repos is an array, not a mapping".to_owned())
        );
    }

    #[test]
    fn a_damaged_claim_pr_fails_the_list() {
        let state = json!({ "workspaces": { "w": { "repos": { "app": { "pr": "7" } } } } });
        let found = review_rows(&state, NOW, &|_| false, &|_, _| None, &|_| None);

        assert_eq!(
            found.err().map(|fault| fault.to_string()),
            Some("state.json: workspaces.w.repos.app.pr is a string, not a PR number".to_owned())
        );
    }

    #[test]
    fn a_risk_keeps_its_lines() {
        let found = review_rows(
            &state(),
            NOW,
            &|_| false,
            &|_, _| Some("aaa".to_owned()),
            &|_| None,
        )
        .expect("rows");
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
    fn stats_reads_idle_from_the_perf_views_and_findings_from_the_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join(".overbridge");

        std::fs::create_dir_all(&meta).expect("meta");
        let perf = json!({ "at": NOW - 1_000, "idleDays": 3, "idle": [{ "ws": "old", "idleDays": 9, "lastTurnAt": 5 }], "windows": {} }).to_string();
        let model = stats(&meta, NOW, &perf).expect("stats");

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
