//! The removal worker's pre-removal checks: is the workspace still cleanable, and what stage its work had reached.

use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_git::{Git, GitRead as _};
use ob_pty::supervise::now_ms;
use serde_json::Value;

use crate::add::lookup_repo;
use crate::next::{count_proposals, live_state};
use crate::rm::{claims_of, listed_workspaces};
use crate::rm_cache::{Record, claimed_cache, has_merged, has_open_pr, top_record};
use crate::rm_types::{Claim, tree};
use crate::rm_unsaved::{Site, no_unsaved_work};
use ob_proc::tree::is_orchestration_tab;

/// The branch prefix of work started with no item.
const TASK_BRANCH_PREFIX: &str = "task/";

/// Every stage a progress bar can be at, in lifecycle order.
const STAGES: [&str; 16] = [
    "plan",
    "implement",
    "check",
    "check-fix",
    "mob-review",
    "review-fix",
    "pr",
    "ci",
    "ci-fix",
    "ai-review",
    "ai-fix",
    "human-review",
    "human-fix",
    "sync-main",
    "mergeable",
    "merged",
];

/// What `cleanable` reads of one workspace.
pub(crate) struct Subject<'subject> {
    pub(crate) site: &'subject Site<'subject>,
    /// The workspace's record in `state.json`.
    pub(crate) record: &'subject Record,
    pub(crate) top: Option<&'subject Record>,
    pub(crate) now_ms: u64,
    pub(crate) git_limit: Duration,
}

/// Why a workspace cannot be wiped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Kept {
    #[error("is an orchestration, admin or review workspace, or has proposals waiting on you")]
    Excluded,
    #[error(
        "is not finished (no merged or open PR, no live cleanup mark, and not a task branch without commits)"
    )]
    Unfinished,
    #[error("is no longer clean (uncommitted or unpushed work)")]
    Unsaved,
    #[error("has unknown pull requests (the server holds none)")]
    Unknown,
}

/// Whether JavaScript reads a record field as true.
pub(crate) fn field_truthy(record: &Record, key: &str) -> bool {
    match record.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|found| found != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// Whether the user closed the session on purpose: the agent record says `end` for `prompt_input_exit`.
fn ended_for_good(meta: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta.join("agent").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|record| {
            record.get("state").and_then(Value::as_str) == Some("end")
                && record.get("reason").and_then(Value::as_str) == Some("prompt_input_exit")
        })
}

/// Every claimed branch is a `task/` branch with no PR and no commits past the default branch. An unreadable default branch keeps the workspace.
fn task_without_commits(subject: &Subject<'_>, git: &Git) -> bool {
    let claimed: Vec<&Claim> = subject
        .site
        .claims
        .iter()
        .filter(|claim| {
            claim
                .branch
                .as_deref()
                .is_some_and(|branch| !branch.is_empty())
        })
        .collect();
    let root = &subject.site.env.root;

    !claimed.is_empty()
        && claimed.iter().all(|claim| {
            let task = claim
                .branch
                .as_deref()
                .is_some_and(|branch| branch.starts_with(TASK_BRANCH_PREFIX))
                && claim.pr.is_none();
            let past = || {
                let spec = lookup_repo(root, &claim.repo).ok()?;
                let default = ob_git::default_branch(root, &spec, subject.git_limit).ok()?;

                git.commits_past(
                    &tree(root, subject.site.ws, &claim.repo),
                    &format!("origin/{default}"),
                )
            };

            task && past() == Some(0)
        })
}

/// Cleanable when no work would be lost and one of these holds.
///
/// Every claimed PR merged, the agent is empty, the session was closed on purpose, a claimed branch has an open
/// PR, the cleanup mark is live, or it is a task workspace with no commits.
pub(crate) fn cleanable(subject: &Subject<'_>) -> Result<(), Kept> {
    let (site, record) = (subject.site, subject.record);
    let meta = site.env.meta();

    if is_orchestration_tab(site.ws)
        || field_truthy(record, "review")
        || record.get("admin").is_some()
    {
        return Err(Kept::Excluded);
    }
    let git = Git::default();
    let Some(top) = subject.top else {
        return Err(Kept::Unknown);
    };
    let cache = claimed_cache(top.clone(), site.claims);
    if !has_merged(&cache) && count_proposals(&meta, site.ws, &["pending", "changed"]) > 0 {
        return Err(Kept::Excluded);
    }
    let finished = has_merged(&cache)
        || has_open_pr(&cache)
        || live_state(&meta, site.ws, i128::from(subject.now_ms)) == Some("empty")
        || ended_for_good(&meta, site.ws)
        || ob_guard::rm_allow::marked(&site.env.root, site.ws, record)
        || task_without_commits(subject, &git);

    if !finished {
        return Err(Kept::Unfinished);
    }

    if no_unsaved_work(site, &git, subject.top) {
        Ok(())
    } else {
        Err(Kept::Unsaved)
    }
}

/// Read from this machine's state and git; `false` for a workspace the state does not list or whose claims cannot be read.
#[must_use]
pub fn workspace_cleanable(env: &Env, ws: &str, git_limit: Duration, held: Option<Value>) -> bool {
    cleanup_refusal(env, ws, git_limit, held).is_none()
}

#[must_use]
pub fn cleanup_refusal(
    env: &Env,
    ws: &str,
    git_limit: Duration,
    held: Option<Value>,
) -> Option<String> {
    let unread = |why: String| Some(format!("{ws} cannot be read: {why}"));
    let listed = match listed_workspaces(env) {
        Ok(listed) => listed,
        Err(fault) => return unread(fault.to_string()),
    };
    let Some(record) = listed.get(ws).and_then(Value::as_object) else {
        return Some(format!("{ws} is not a listed workspace"));
    };
    let claims = match claims_of(ws, record) {
        Ok(claims) => claims,
        Err(fault) => return unread(fault.to_string()),
    };
    let site = Site {
        env,
        ws,
        claims: &claims,
    };

    let top = top_record(held);

    cleanable(&Subject {
        site: &site,
        record,
        top: top.as_ref(),
        now_ms: now_ms(),
        git_limit,
    })
    .err()
    .map(|kept| format!("{ws} {kept}"))
}

/// The stage last recorded for the workspace, when it was recorded since `since_ms`.
pub(crate) fn recorded_stage(meta: &Path, ws: &str, since_ms: u64) -> Option<&'static str> {
    let mark: Value =
        std::fs::read_to_string(meta.join("progress").join(format!("{ws}.stage.json")))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())?;
    let stage = STAGES
        .iter()
        .find(|known| Some(**known) == mark.get("stage").and_then(Value::as_str))?;
    let at = mark.get("at").and_then(Value::as_u64)?;

    (at >= since_ms).then_some(*stage)
}

/// When the workspace was created, in ms; 0 when it has no usable time (`Number.isNaN`).
pub(crate) fn created_ms(record: &Record) -> u64 {
    record
        .get("created")
        .and_then(Value::as_str)
        .and_then(ob_gh::parse_utc)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn world(state: &str) -> (tempfile::TempDir, Env) {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path().join(".overbridge");

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), state).expect("state");
        let env = Env {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            name: None,
        };

        (dir, env)
    }

    #[test]
    fn a_merged_workspace_with_no_checkout_left_is_cleanable() {
        let (_dir, env) = world(
            r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{"branch":"feat/9-x","pr":9}}}}}"#,
        );
        let merged = || {
            Some(serde_json::json!({
                "links": [], "at": 1, "merged": {"web": "abc"}, "branches": {"web": "feat/9-x"}
            }))
        };

        assert_eq!(
            workspace_cleanable(&env, "w1", Duration::from_secs(5), merged()),
            true
        );
        assert_eq!(
            workspace_cleanable(&env, "w2", Duration::from_secs(5), merged()),
            false
        );
    }

    #[test]
    fn a_refusal_says_why() {
        let (_dir, env) =
            world(r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{"branch":"feat/9-x"}}}}}"#);
        let held = Some(serde_json::json!({ "links": [], "at": 1 }));

        assert_eq!(
            [
                cleanup_refusal(&env, "w1", Duration::from_secs(5), held),
                cleanup_refusal(&env, "w1", Duration::from_secs(5), None),
            ],
            [
                Some(
                    "w1 is not finished (no merged or open PR, no live cleanup mark, and not a task branch without commits)"
                        .to_owned()
                ),
                Some("w1 has unknown pull requests (the server holds none)".to_owned()),
            ]
        );
    }

    #[test]
    fn a_workspace_with_no_finished_work_is_not_cleanable() {
        let (_dir, env) =
            world(r#"{"version":1,"workspaces":{"w1":{"repos":{"web":{"branch":"feat/9-x"}}}}}"#);
        let held = Some(serde_json::json!({ "links": [], "at": 1 }));

        assert_eq!(
            workspace_cleanable(&env, "w1", Duration::from_secs(5), held),
            false
        );
    }

    #[rstest]
    #[case(r#"{"stage":"ci","at":2000}"#, 1000, Some("ci"))]
    #[case(r#"{"stage":"ci","at":999}"#, 1000, None)]
    #[case(r#"{"stage":"nope","at":2000}"#, 0, None)]
    #[case(r#"{"stage":"merged"}"#, 0, None)]
    #[case("not json", 0, None)]
    fn a_stage_counts_when_recorded_since_creation(
        #[case] text: &str,
        #[case] since: u64,
        #[case] want: Option<&str>,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("progress")).expect("progress folder");
        std::fs::write(dir.path().join("progress/w1.stage.json"), text).expect("mark");

        assert_eq!(recorded_stage(dir.path(), "w1", since), want);
    }

    #[rstest]
    #[case(r#"{"state":"end","reason":"prompt_input_exit"}"#, true)]
    #[case(r#"{"state":"end","reason":"clear"}"#, false)]
    #[case(r#"{"state":"busy","reason":"prompt_input_exit"}"#, false)]
    fn only_a_session_closed_on_purpose_ended_for_good(#[case] text: &str, #[case] want: bool) {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("agent")).expect("agent folder");
        std::fs::write(dir.path().join("agent/w1.json"), text).expect("record");

        assert_eq!(ended_for_good(dir.path(), "w1"), want);
    }

    #[rstest]
    #[case::merged(r#"{"links":[],"at":1,"merged":{}}"#, Ok(()))]
    #[case::unmerged(r#"{"links":[],"at":1}"#, Err(Kept::Excluded))]
    fn open_proposals_keep_only_an_unmerged_workspace(
        #[case] cache: &str,
        #[case] want: Result<(), Kept>,
    ) {
        let (_dir, env) = world("{}");
        let top = top_record(serde_json::from_str(cache).ok());
        let meta = env.meta();
        std::fs::create_dir_all(meta.join("propose")).expect("propose folder");
        std::fs::write(
            meta.join("propose/w1.json"),
            r#"{"v":1,"nextId":2,"proposals":[{"id":1,"rev":1,"dir":"/x","file":"a","kind":"comments","why":"w","diff":"d","applied":false,"status":"pending"}]}"#,
        )
        .expect("proposals");
        let record = Record::new();
        let site = Site {
            env: &env,
            ws: "w1",
            claims: &[],
        };
        let subject = Subject {
            site: &site,
            record: &record,
            top: top.as_ref(),
            now_ms: 0,
            git_limit: Duration::from_secs(5),
        };

        assert_eq!(cleanable(&subject), want);
    }
}
