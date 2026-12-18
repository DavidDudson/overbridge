//! The checks the removal worker makes before it removes anything: is the workspace still cleanable (`cleanable` and
//! `taskWithoutCommits` of `src/top.ts`), and what stage its work had reached (`recordedStage` of `src/stage-track.ts`).

use std::path::Path;
use std::time::Duration;

use ob_git::{Git, GitRead as _};
use serde_json::Value;

use crate::add::lookup_repo;
use crate::next::{count_proposals, live_state};
use crate::rm_cache::{Record, claimed_cache, has_merged, has_open_pr, read_top_cache};
use crate::rm_types::{Claim, tree};
use crate::rm_unsaved::{Site, no_unsaved_work};
use ob_proc::tree::is_orchestration_tab;

/// The branch prefix of work started with no item (`TASK_BRANCH_PREFIX`).
const TASK_BRANCH_PREFIX: &str = "task/";

/// Every stage a progress bar can be at, in lifecycle order (`STAGES`).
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
    pub(crate) now_ms: u64,
    pub(crate) git_limit: Duration,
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

/// Whether the user closed the session on purpose: the agent record says `end` for `prompt_input_exit` (`sessionEndedForGood`).
fn ended_for_good(meta: &Path, ws: &str) -> bool {
    std::fs::read_to_string(meta.join("agent").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|record| {
            record.get("state").and_then(Value::as_str) == Some("end")
                && record.get("reason").and_then(Value::as_str) == Some("prompt_input_exit")
        })
}

/// Every claimed branch is a `task/` branch with no PR and no commits past its repo's default branch (`taskWithoutCommits`). A repo whose
/// default branch cannot be read keeps the workspace.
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

/// Whether the workspace can be wiped (`cleanable`): every claimed PR has merged, its agent is empty, its session was closed on purpose,
/// a claimed branch has an open PR, or it is a task workspace that made no commits; and no work would be lost.
pub(crate) fn cleanable(subject: &Subject<'_>) -> bool {
    let (site, record) = (subject.site, subject.record);
    let meta = site.env.meta();

    if is_orchestration_tab(site.ws)
        || field_truthy(record, "review")
        || record.get("admin").is_some()
        || count_proposals(&meta, site.ws, &["pending", "changed"]) > 0
    {
        return false;
    }
    let git = Git::default();
    let cache = claimed_cache(read_top_cache(&meta, site.ws), site.claims);
    let finished = has_merged(&cache)
        || has_open_pr(&cache)
        || live_state(&meta, site.ws, i128::from(subject.now_ms)) == Some("empty")
        || ended_for_good(&meta, site.ws)
        || task_without_commits(subject, &git);

    finished && no_unsaved_work(site, &git)
}

/// The stage last recorded for the workspace, when it was recorded since `since_ms` (`recordedStage`).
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
}
