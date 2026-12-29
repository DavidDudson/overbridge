//! The [`crate::steps::Evidence`] for one commit, from the parts of the reply that [`super::query_part`] asks for.

use serde_json::Value;

use super::text;
use crate::ReleaseSection;
use crate::steps::StepState;

/// What is asked of each commit a release could be cut from.
pub(super) const COMMIT_FIELDS: &str = "oid status { state } checkSuites(first: 30) { pageInfo { hasNextPage } nodes { status conclusion \
     checkRuns { totalCount } \
     passed: checkRuns(filterBy: {conclusions: [SUCCESS]}) { totalCount } workflowRun { createdAt file { path } } } }";

fn suites(commit: &Value) -> impl Iterator<Item = &Value> {
    commit
        .pointer("/checkSuites/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn is_release(suite: &Value, config: &ReleaseSection) -> bool {
    let path = text(suite, "/workflowRun/file/path");

    config.workflow.as_deref().is_some_and(|workflow| {
        path.is_some_and(|path| {
            path == workflow || path.strip_prefix(".github/workflows/") == Some(workflow)
        })
    })
}

/// One check suite; none when it says nothing either way.
fn suite_state(suite: &Value) -> Option<StepState> {
    match (text(suite, "/status")?, text(suite, "/conclusion")) {
        ("WAITING", _) => Some(StepState::Waiting),
        ("COMPLETED", Some("SUCCESS" | "NEUTRAL")) => Some(StepState::Done),
        ("COMPLETED", Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE")) => Some(StepState::Failed),
        ("COMPLETED", _) => None,
        _ => Some(StepState::Running),
    }
}

/// Every check but the release workflow: any failure, else any still going, else any pass.
pub(super) fn ci(commit: &Value, config: &ReleaseSection) -> StepState {
    // an installed app leaves an empty suite queued for good
    let ran = |suite: &&Value| {
        !suite["workflowRun"].is_null()
            || suite
                .pointer("/checkRuns/totalCount")
                .and_then(Value::as_u64)
                .is_some_and(|count| count > 0)
    };
    let status = match text(commit, "/status/state") {
        Some("SUCCESS") => Some(StepState::Done),
        Some("FAILURE" | "ERROR") => Some(StepState::Failed),
        Some(_) => Some(StepState::Running),
        None => None,
    };
    let found: Vec<StepState> = suites(commit)
        .filter(ran)
        .filter(|suite| !is_release(suite, config))
        .filter_map(suite_state)
        .chain(status)
        .collect();

    let cut = commit
        .pointer("/checkSuites/pageInfo/hasNextPage")
        .and_then(Value::as_bool)
        == Some(true);

    [
        StepState::Failed,
        StepState::Running,
        StepState::Waiting,
        StepState::Done,
    ]
    .into_iter()
    .find(|state| found.contains(state))
    // a suite past the first page may have failed
    .filter(|state| !(cut && *state == StepState::Done))
    .unwrap_or_default()
}

/// The release workflow's newest run on the commit.
pub(super) fn run(commit: &Value, config: &ReleaseSection) -> StepState {
    newest_run(commit, config)
        .and_then(suite_state)
        .unwrap_or_default()
}

/// Whether a job of that run has passed.
pub(super) fn passed(commit: &Value, config: &ReleaseSection) -> bool {
    newest_run(commit, config)
        .and_then(|suite| suite.pointer("/passed/totalCount"))
        .and_then(Value::as_u64)
        .is_some_and(|count| count > 0)
}

fn newest_run<'a>(commit: &'a Value, config: &ReleaseSection) -> Option<&'a Value> {
    suites(commit)
        .filter(|suite| is_release(suite, config))
        .max_by_key(|suite| text(suite, "/workflowRun/createdAt"))
}

/// The newest deployment of `oid` among those asked under `field`.
pub(super) fn deployment(repo: &Value, field: &str, oid: &str) -> StepState {
    let newest = repo
        .get(field)
        .and_then(|asked| asked.get("nodes"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|node| text(node, "/commitOid") == Some(oid));

    match newest.and_then(|node| text(node, "/latestStatus/state")) {
        // a deployment a later one replaced reads INACTIVE, and it did succeed
        Some("SUCCESS" | "INACTIVE") => StepState::Done,
        Some("IN_PROGRESS" | "QUEUED" | "PENDING") => StepState::Running,
        Some("WAITING") => StepState::Waiting,
        Some("FAILURE" | "ERROR") => StepState::Failed,
        _ => StepState::NotReached,
    }
}
