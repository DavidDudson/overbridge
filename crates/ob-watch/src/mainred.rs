//! Main-wide CI breakage: the checks red on a repo's default branch, read for every repo in one GraphQL call.
//!
//! A check red there is red on every PR, so the watch tells one workspace to fix it, not all of them.

use std::collections::{BTreeMap, BTreeSet};

use ob_ids::RepoSlug;
use ob_prlist::Bots;
use ob_time::parse_utc;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::facts::{
    CheckContext, FAILED_CONCLUSIONS, FAILED_STATES, MainBreak, advisory_failed, failing_checks,
};

const BEFORE_OWNER: &str = r#":repository(owner:""#;
const BEFORE_NAME: &str = r#"",name:""#;
const AFTER_NAME: &str = r#""){defaultBranchRef{name target{...on Commit{oid url messageHeadline associatedPullRequests(first:1){nodes{number}} statusCheckRollup{state contexts(first:100){totalCount nodes{__typename ...on CheckRun{name status conclusion startedAt completedAt detailsUrl checkSuite{workflowRun{workflow{name}}}} ...on StatusContext{context state createdAt targetUrl}}}}"#;
/// The newest commits of the branch, the head first, with only what tells how each ended.
const HISTORY: &str = " history(first:16){nodes{oid parents(first:1){nodes{oid}} associatedPullRequests(first:1){nodes{number author{login}}} statusCheckRollup{state contexts(first:50){totalCount nodes{__typename ...on CheckRun{name status conclusion} ...on StatusContext{context state}}}}}}";
const AFTER_HISTORY: &str = "}}}}";

/// Why a reply could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MainRedError {
    /// The reply was not JSON.
    #[error("GitHub reply was not JSON")]
    NotJson,
    /// The reply had no `data`.
    #[error("GitHub reply had no data")]
    NoData,
}

/// The slugs worth asking about, in order, with no repeats.
fn wanted(slugs: &[String]) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    slugs
        .iter()
        .map(String::as_str)
        .filter(|slug| slug.parse::<RepoSlug>().is_ok() && seen.insert(*slug))
        .collect()
}

fn alias(index: usize) -> String {
    format!("r{index}")
}

/// The query for the default branch's latest checks of each of `slugs`; a slug that is not `owner/name` is left out.
#[must_use]
pub fn main_red_query(slugs: &[String]) -> String {
    query(slugs, "")
}

fn query(slugs: &[String], history: &str) -> String {
    // the status read also asks for the name GitHub now gives each repo, which costs no points
    let name_now = if history.is_empty() {
        ""
    } else {
        "nameWithOwner "
    };
    let after_name = AFTER_NAME.replacen("){", &format!("){{{name_now}"), 1);
    let repos = slugs
        .iter()
        .filter(|slug| slug.parse::<RepoSlug>().is_ok())
        .enumerate()
        .map(|(index, slug)| {
            let (owner, name) = slug.split_once('/').unwrap_or_default();
            format!(
                "{}{BEFORE_OWNER}{owner}{BEFORE_NAME}{name}{after_name}{history}{AFTER_HISTORY}",
                alias(index)
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("query{{rateLimit{{cost remaining resetAt}} {repos}}}")
}

fn text(node: &Value, key: &str) -> Option<String> {
    node.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MainStatus {
    Passing,
    Failing,
    Running,
}

/// How one check on the default branch ended, or that it has not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckResult {
    Passed,
    Failed,
    Running,
    Skipped,
}

/// One check run or commit status; times are epoch ms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MainCheck {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    pub result: CheckResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Names of the same workflow's checks this one waits on; the reader fills them from the workflow files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

/// The merge a red branch broke on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BreakingMerge {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Merges since, not counting the one that broke it.
    pub on_top: u64,
}

/// A default branch's head and its checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MainRead {
    pub state: MainStatus,
    pub branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The head commit's page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The head commit's subject.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    /// The PR that brought the head commit in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    pub checks: Vec<MainCheck>,
    /// Checks past the first page, which were not read.
    #[serde(skip_serializing_if = "is_zero")]
    pub unread: u64,
    /// How the newest commits ended, the head first; empty when the history was not read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<CheckResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broke: Option<BreakingMerge>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_zero(count: &u64) -> bool {
    *count == 0
}

fn result_of(node: &Value) -> CheckResult {
    let status = text(node, "status");
    let (ended, failed) = match status {
        Some(_) => (text(node, "conclusion"), FAILED_CONCLUSIONS.as_slice()),
        None => (text(node, "state"), FAILED_STATES.as_slice()),
    };

    match (status.as_deref(), ended.as_deref()) {
        (Some(status), _) if status != "COMPLETED" => CheckResult::Running,
        (_, Some("PENDING" | "EXPECTED")) => CheckResult::Running,
        (_, Some("SUCCESS")) => CheckResult::Passed,
        (_, Some(ended)) if failed.contains(&ended) => CheckResult::Failed,
        _ => CheckResult::Skipped,
    }
}

fn check_of(node: &Value) -> Option<MainCheck> {
    let time = |key: &str| text(node, key).and_then(|at| parse_utc(&at));
    let workflow = node
        .pointer("/checkSuite/workflowRun/workflow")
        .and_then(|workflow| text(workflow, "name"));

    Some(MainCheck {
        name: text(node, "name").or_else(|| text(node, "context"))?,
        workflow,
        result: result_of(node),
        started_at: time("startedAt").or_else(|| time("createdAt")),
        completed_at: time("completedAt"),
        url: text(node, "detailsUrl").or_else(|| text(node, "targetUrl")),
        needs: Vec::new(),
    })
}

struct Rollup {
    slug: String,
    branch: String,
    head: Option<String>,
    url: Option<String>,
    headline: Option<String>,
    pr: Option<u64>,
    unread: u64,
    state: Option<String>,
    failing: Vec<String>,
    muted: bool,
    checks: Vec<MainCheck>,
    history: Vec<Past>,
}

/// The checks a rollup lists.
fn nodes_of(rollup: &Value) -> Vec<&Value> {
    rollup
        .pointer("/contexts/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|node| node.is_object())
        .collect()
}

fn contexts_of(nodes: &[&Value]) -> Vec<CheckContext> {
    nodes
        .iter()
        .map(|node| CheckContext {
            name: text(node, "name"),
            context: text(node, "context"),
            status: text(node, "status"),
            conclusion: text(node, "conclusion"),
            state: text(node, "state"),
        })
        .collect()
}

/// A review bot alone never makes a commit red.
fn status_of(state: Option<&str>, failing: &[String], muted: bool) -> MainStatus {
    match state {
        _ if !failing.is_empty() => MainStatus::Failing,
        Some("PENDING" | "EXPECTED") => MainStatus::Running,
        Some("FAILURE" | "ERROR") if !muted => MainStatus::Failing,
        _ => MainStatus::Passing,
    }
}

/// One commit of the branch's history.
struct Past {
    result: CheckResult,
    pr: Option<u64>,
    author: Option<String>,
}

/// A pass only when the list shows one, a failure only when a check failed rather than was cancelled.
fn result_of_commit(bots: Bots, rollup: &Value) -> CheckResult {
    let nodes = nodes_of(rollup);
    let contexts = contexts_of(&nodes);
    let status = status_of(
        text(rollup, "state").as_deref(),
        &failing_checks(bots, &contexts),
        advisory_failed(bots, &contexts),
    );
    let cut = rollup
        .pointer("/contexts/totalCount")
        .and_then(Value::as_u64)
        .is_some_and(|total| total > u64::try_from(nodes.len()).unwrap_or(u64::MAX));
    let cancelled = |node: &&Value| text(node, "conclusion").as_deref() == Some("CANCELLED");
    let only_cancelled = !cut
        && nodes.iter().any(cancelled)
        && !nodes
            .iter()
            .any(|node| !cancelled(node) && result_of(node) == CheckResult::Failed);
    let none_passed = !nodes.is_empty()
        && !nodes.iter().any(|node| {
            result_of(node) == CheckResult::Passed
                && !text(node, "name")
                    .or_else(|| text(node, "context"))
                    .is_some_and(|name| bots.is_advisory(&name))
        });

    match status {
        MainStatus::Running => CheckResult::Running,
        MainStatus::Failing if only_cancelled => CheckResult::Skipped,
        MainStatus::Failing => CheckResult::Failed,
        MainStatus::Passing
            if none_passed
                || (cut
                    && matches!(text(rollup, "state").as_deref(), Some("FAILURE" | "ERROR"))) =>
        {
            CheckResult::Skipped
        }
        MainStatus::Passing => CheckResult::Passed,
    }
}

/// The head and each first parent after it, so a merged branch's own commits are left out.
fn first_parents<'reply>(
    commits: impl Iterator<Item = &'reply Value>,
) -> impl Iterator<Item = &'reply Value> {
    commits
        .scan(None::<String>, |next, commit| {
            let on_line = next.is_none() || text(commit, "oid") == *next;
            if on_line {
                *next = commit
                    .pointer("/parents/nodes/0/oid")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            Some(on_line.then_some(commit))
        })
        .flatten()
}

fn past_of(bots: Bots, commit: &Value) -> Past {
    let result = commit
        .get("statusCheckRollup")
        .filter(|rollup| rollup.is_object())
        .map_or(CheckResult::Skipped, |rollup| {
            result_of_commit(bots, rollup)
        });
    let pr = commit.pointer("/associatedPullRequests/nodes/0");

    Past {
        result,
        pr: pr.and_then(|pr| pr.get("number")?.as_u64()),
        author: pr.and_then(|pr| pr.pointer("/author/login")?.as_str().map(str::to_owned)),
    }
}

/// The oldest failure since the last pass. None without a pass to bound it, so a longer break blames no merge.
fn broke(history: &[Past]) -> Option<BreakingMerge> {
    let passed = history
        .iter()
        .position(|past| past.result == CheckResult::Passed)?;
    let (index, breaking) = history
        .iter()
        .take(passed)
        .enumerate()
        .rfind(|(_, past)| past.result == CheckResult::Failed)?;
    let above = || history.iter().take(index);
    let merged: BTreeSet<u64> = above()
        .filter_map(|past| past.pr)
        .filter(|pr| Some(*pr) != breaking.pr)
        .collect();
    let direct = above().filter(|past| past.pr.is_none()).count();

    Some(BreakingMerge {
        pr: breaking.pr,
        author: breaking.author.clone(),
        on_top: u64::try_from(merged.len().saturating_add(direct)).unwrap_or(u64::MAX),
    })
}

fn rollups(bots: Bots, out: &str, slugs: &[String]) -> Result<Vec<Rollup>, MainRedError> {
    let body: Value = serde_json::from_str(out)
        .ok()
        .ok_or(MainRedError::NotJson)?;
    let data = body
        .get("data")
        .filter(|node| node.is_object())
        .ok_or(MainRedError::NoData)?;
    Ok(slugs
        .iter()
        .filter(|slug| slug.parse::<RepoSlug>().is_ok())
        .enumerate()
        .filter_map(|(index, slug)| {
            let reference = data.get(alias(index))?.get("defaultBranchRef")?;
            let branch = text(reference, "name").filter(|branch| !branch.is_empty())?;
            let target = reference.get("target")?;
            let rollup = target
                .get("statusCheckRollup")
                .filter(|reference| reference.is_object())?;
            let nodes = nodes_of(rollup);
            let contexts = contexts_of(&nodes);
            let commits = target
                .pointer("/history/nodes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            let history: Vec<Past> = first_parents(commits)
                .map(|commit| past_of(bots, commit))
                .collect();
            Some(Rollup {
                slug: slug.clone(),
                branch,
                head: text(target, "oid"),
                url: text(target, "url"),
                headline: text(target, "messageHeadline"),
                pr: target
                    .pointer("/associatedPullRequests/nodes/0/number")
                    .and_then(Value::as_u64),
                unread: rollup
                    .get("contexts")
                    .and_then(|ctx| ctx.get("totalCount"))
                    .and_then(Value::as_u64)
                    .map_or(0, |total| {
                        total.saturating_sub(u64::try_from(nodes.len()).unwrap_or(u64::MAX))
                    }),
                checks: nodes
                    .iter()
                    .filter_map(|node| check_of(node))
                    .filter(|check| !bots.is_advisory(&check.name))
                    .collect(),
                state: text(rollup, "state"),
                failing: failing_checks(bots, &contexts),
                muted: advisory_failed(bots, &contexts),
                history,
            })
        })
        .collect())
}

/// The red checks of each repo in a reply; a repo the reply does not show (no access, no default branch) is absent.
///
/// # Errors
/// [`MainRedError::NotJson`] when `out` is not JSON, [`MainRedError::NoData`] when the reply has no `data` object.
pub fn parse_main_red(
    bots: Bots,
    out: &str,
    slugs: &[String],
) -> Result<BTreeMap<String, MainBreak>, MainRedError> {
    Ok(rollups(bots, out, slugs)?
        .into_iter()
        .map(|found| {
            let broken = MainBreak {
                branch: found.branch,
                failing: found.failing,
            };

            (found.slug, broken)
        })
        .collect())
}

/// The red checks of each of `slugs`' default branches.
///
/// Empty when GitHub could not be read, so nothing is claimed red.
/// `run` sends one query through `gh api graphql` and returns what it printed (it prints the other repos even when one errors).
pub fn read_main_red(
    bots: Bots,
    slugs: &[String],
    run: impl FnOnce(&str) -> String,
) -> BTreeMap<String, MainBreak> {
    let wanted: Vec<String> = wanted(slugs).into_iter().map(str::to_owned).collect();
    if wanted.is_empty() {
        return BTreeMap::new();
    }
    let out = run(&main_red_query(&wanted));
    parse_main_red(bots, &out, &wanted).unwrap_or_default()
}

/// Each asked slug of a status reply that GitHub now knows by another name, with that name.
#[must_use]
pub fn renamed(out: &str, slugs: &[String]) -> BTreeMap<String, String> {
    let body: Value = serde_json::from_str(out).unwrap_or_default();

    wanted(slugs)
        .into_iter()
        .enumerate()
        .filter_map(|(index, slug)| {
            let now = body
                .pointer(&format!("/data/{}/nameWithOwner", alias(index)))?
                .as_str()?;

            (!now.eq_ignore_ascii_case(slug)).then(|| (slug.to_owned(), now.to_owned()))
        })
        .collect()
}

/// The slugs of a reply whose default branch head has no check.
#[must_use]
pub fn without_checks(out: &str, slugs: &[String]) -> BTreeSet<String> {
    let body: Value = serde_json::from_str(out).unwrap_or_default();

    wanted(slugs)
        .into_iter()
        .enumerate()
        .filter(|(index, _)| {
            body.pointer(&format!(
                "/data/{}/defaultBranchRef/target/statusCheckRollup",
                alias(*index)
            ))
            .is_some_and(Value::is_null)
        })
        .map(|(_, slug)| slug.to_owned())
        .collect()
}

pub fn read_main_status(
    bots: Bots,
    slugs: &[String],
    run: impl FnOnce(&str) -> String,
) -> Option<BTreeMap<String, MainRead>> {
    let wanted: Vec<String> = wanted(slugs).into_iter().map(str::to_owned).collect();
    if wanted.is_empty() {
        return Some(BTreeMap::new());
    }
    let out = run(&query(&wanted, HISTORY));
    let found = rollups(bots, &out, &wanted).ok()?;

    Some(
        found
            .into_iter()
            .map(|found| {
                let status = status_of(found.state.as_deref(), &found.failing, found.muted);

                let read = MainRead {
                    state: status,
                    branch: found.branch,
                    head: found.head,
                    url: found.url,
                    headline: found.headline,
                    pr: found.pr,
                    checks: found.checks,
                    unread: found.unread,
                    broke: broke(&found.history),
                    history: found.history.iter().map(|past| past.result).collect(),
                };

                (found.slug, read)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit_bots::BOTS;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn slugs(list: &[&str]) -> Vec<String> {
        list.iter().map(|slug| (*slug).to_owned()).collect()
    }

    #[rstest]
    #[case::green("SUCCESS", "ci", "SUCCESS", MainStatus::Passing)]
    #[case::pending("PENDING", "ci", "", MainStatus::Running)]
    #[case::red_while_pending("PENDING", "ci", "FAILURE", MainStatus::Failing)]
    #[case::red_with_no_listed_failure("FAILURE", "ci", "CANCELLED", MainStatus::Failing)]
    #[case::errored("ERROR", "ci", "", MainStatus::Failing)]
    #[case::only_the_review_bot_is_red("FAILURE", "CodeRabbit", "FAILURE", MainStatus::Passing)]
    fn a_default_branch_reads_as_one_status(
        #[case] rollup: &str,
        #[case] name: &str,
        #[case] conclusion: &str,
        #[case] want: MainStatus,
    ) {
        let reply = json!({"data": {"r0": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": {
            "state": rollup,
            "contexts": {"nodes": [{"name": name, "status": "COMPLETED", "conclusion": conclusion}]},
        }}}}}});

        let got = read_main_status(BOTS, &slugs(&["o/a"]), |_| reply.to_string());

        let got = got.and_then(|read| read.get("o/a").map(|read| read.state));
        assert_eq!(got, Some(want));
    }

    #[test]
    fn a_default_branch_reads_with_each_check_and_its_times() {
        let reply = json!({"data": {"r0": {"defaultBranchRef": {"name": "main", "target": {"oid": "abc123", "url": "https://github.com/o/a/commit/abc123", "statusCheckRollup": {
            "state": "PENDING",
            "contexts": {"nodes": [
                {"name": "test", "status": "COMPLETED", "conclusion": "FAILURE",
                 "startedAt": "1970-01-01T00:00:01Z", "completedAt": "1970-01-01T00:00:05Z",
                 "detailsUrl": "https://ci/1", "checkSuite": {"workflowRun": {"workflow": {"name": "ci"}}}},
                {"name": "gui", "status": "IN_PROGRESS", "conclusion": null, "checkSuite": {"workflowRun": null}},
                {"context": "ext", "state": "SUCCESS", "createdAt": "1970-01-01T00:00:02Z", "targetUrl": "https://ci/2"},
                {"name": "docs", "status": "COMPLETED", "conclusion": "CANCELLED"},
                {"name": "CodeRabbit", "status": "COMPLETED", "conclusion": "FAILURE"},
            ]},
        }}}}}});

        let got = read_main_status(BOTS, &slugs(&["o/a"]), |_| reply.to_string());

        let check = |name: &str, result| MainCheck {
            name: name.to_owned(),
            workflow: None,
            result,
            started_at: None,
            completed_at: None,
            url: None,
            needs: Vec::new(),
        };
        let want = MainRead {
            headline: None,
            pr: None,
            state: MainStatus::Failing,
            branch: "main".to_owned(),
            head: Some("abc123".to_owned()),
            url: Some("https://github.com/o/a/commit/abc123".to_owned()),
            unread: 0,
            history: vec![],
            broke: None,
            checks: vec![
                MainCheck {
                    workflow: Some("ci".to_owned()),
                    started_at: Some(1_000),
                    completed_at: Some(5_000),
                    url: Some("https://ci/1".to_owned()),
                    needs: Vec::new(),
                    ..check("test", CheckResult::Failed)
                },
                check("gui", CheckResult::Running),
                MainCheck {
                    started_at: Some(2_000),
                    url: Some("https://ci/2".to_owned()),
                    needs: Vec::new(),
                    ..check("ext", CheckResult::Passed)
                },
                check("docs", CheckResult::Skipped),
            ],
        };
        assert_eq!(got, Some(BTreeMap::from([("o/a".to_owned(), want)])));
    }

    #[test]
    fn only_a_repo_answering_to_another_name_is_renamed() {
        let reply = json!({"data": {
            "r0": {"nameWithOwner": "O/A"},
            "r1": {"nameWithOwner": "o/new"},
            "r2": null,
        }});

        let got = renamed(&reply.to_string(), &slugs(&["o/a", "o/old", "o/gone"]));

        assert_eq!(
            got,
            BTreeMap::from([("o/old".to_owned(), "o/new".to_owned())])
        );
    }

    #[test]
    fn only_a_head_that_answered_with_no_rollup_is_without_checks() {
        let head =
            |rollup: Value| json!({"defaultBranchRef": {"target": {"statusCheckRollup": rollup}}});
        let reply = json!({"data": {"r0": head(Value::Null), "r1": head(json!({})), "r2": null}});

        let got = without_checks(&reply.to_string(), &slugs(&["o/a", "o/b", "o/c"]));

        assert_eq!(got, BTreeSet::from(["o/a".to_owned()]));
    }

    fn commit(state: &str, pr: u64) -> Value {
        json!({
            "associatedPullRequests": {"nodes": [{"number": pr, "author": {"login": "sam"}}]},
            "statusCheckRollup": match state {
                "" => Value::Null,
                rollup => json!({"state": rollup, "contexts": {"nodes": []}}),
            },
        })
    }

    fn broken(pr: u64, on_top: u64) -> BreakingMerge {
        BreakingMerge {
            pr: Some(pr),
            author: Some("sam".to_owned()),
            on_top,
        }
    }

    #[rstest]
    #[case::green(&[("SUCCESS", 2), ("FAILURE", 1)], None)]
    #[case::red_head(&[("FAILURE", 2), ("SUCCESS", 1)], Some((2, 0)))]
    #[case::merges_on_top(&[("FAILURE", 4), ("", 3), ("ERROR", 2), ("SUCCESS", 1)], Some((2, 2)))]
    #[case::still_red_while_running(&[("PENDING", 3), ("FAILURE", 2), ("SUCCESS", 1)], Some((2, 1)))]
    #[case::no_pass_in_reach(&[("FAILURE", 2), ("FAILURE", 1)], None)]
    #[case::unreadable(&[], None)]
    fn history_names_the_merge_that_broke_it(
        #[case] commits: &[(&str, u64)],
        #[case] want: Option<(u64, u64)>,
    ) {
        let nodes: Vec<Value> = commits
            .iter()
            .map(|(state, pr)| commit(state, *pr))
            .collect();
        let reply = json!({"data": {"r0": {"defaultBranchRef": {"name": "main", "target": {
            "statusCheckRollup": {"state": "FAILURE"},
            "history": {"nodes": nodes},
        }}}}});

        let got = read_main_status(BOTS, &slugs(&["o/a"]), |_| reply.to_string())
            .and_then(|mut read| read.remove("o/a"))
            .map(|read| (read.history.len(), read.broke));

        let want = want.map(|(pr, on_top)| broken(pr, on_top));
        assert_eq!(got, Some((commits.len(), want)));
    }

    fn run_of(state: &str, total: u64, checks: &[(&str, &str)]) -> Value {
        let nodes: Vec<Value> = checks
            .iter()
            .map(|(name, conclusion)| json!({"name": name, "status": "COMPLETED", "conclusion": conclusion}))
            .collect();

        json!({"statusCheckRollup": {"state": state, "contexts": {"totalCount": total, "nodes": nodes}}})
    }

    fn history_of(nodes: &[Value]) -> Vec<CheckResult> {
        let reply = json!({"data": {"r0": {"defaultBranchRef": {"name": "main", "target": {
            "statusCheckRollup": {"state": "SUCCESS"},
            "history": {"nodes": nodes},
        }}}}});

        read_main_status(BOTS, &slugs(&["o/a"]), |_| reply.to_string())
            .and_then(|mut read| read.remove("o/a"))
            .map_or_default(|read| read.history)
    }

    #[rstest]
    #[case::cancelled_only(run_of("FAILURE", 1, &[("test", "CANCELLED")]), CheckResult::Skipped)]
    #[case::cancelled_and_failed(run_of("FAILURE", 2, &[("test", "CANCELLED"), ("lint", "FAILURE")]), CheckResult::Failed)]
    #[case::cancelled_and_failed_bot(run_of("FAILURE", 2, &[("test", "CANCELLED"), ("CodeRabbit", "FAILURE")]), CheckResult::Skipped)]
    #[case::cancelled_in_a_cut_list(run_of("FAILURE", 90, &[("test", "CANCELLED")]), CheckResult::Failed)]
    #[case::all_skipped(run_of("SUCCESS", 1, &[("test", "SKIPPED")]), CheckResult::Skipped)]
    #[case::muted_bot(run_of("FAILURE", 2, &[("test", "SUCCESS"), ("CodeRabbit", "FAILURE")]), CheckResult::Passed)]
    #[case::muted_bot_cut_list(run_of("FAILURE", 90, &[("test", "SUCCESS"), ("CodeRabbit", "FAILURE")]), CheckResult::Skipped)]
    fn a_commit_is_dotted_by_what_its_checks_show(
        #[case] commit: Value,
        #[case] want: CheckResult,
    ) {
        assert_eq!(history_of(&[commit]), [want]);
    }

    #[test]
    fn a_merged_branchs_own_commits_are_left_out_of_the_history() {
        let at = |oid: &str, parent: &str, state: &str| {
            json!({"oid": oid, "parents": {"nodes": [{"oid": parent}]},
                "statusCheckRollup": {"state": state}})
        };

        let got = history_of(&[
            at("merge", "base", "FAILURE"),
            at("branch-tip", "base", "PENDING"),
            at("base", "root", "SUCCESS"),
        ]);

        assert_eq!(got, [CheckResult::Failed, CheckResult::Passed]);
    }

    #[test]
    fn every_repo_and_its_history_are_asked_for_in_one_query() {
        let mut asked = Vec::new();

        read_main_status(BOTS, &slugs(&["o/a", "o/b"]), |query| {
            asked.push(query.matches("history(first:16)").count());
            String::new()
        });

        assert_eq!(asked, [2]);
    }

    #[test]
    fn an_unreadable_reply_is_no_status() {
        assert_eq!(
            read_main_status(BOTS, &slugs(&["o/a"]), |_| String::new()),
            None
        );
    }

    #[test]
    fn the_query_names_each_valid_repo_once_and_skips_the_rest() {
        let got = main_red_query(&slugs(&["o/a", "not a slug", "o2/b.c"]));
        let repo = |alias: &str, owner: &str, name: &str| {
            format!(
                "{alias}:repository(owner:\"{owner}\",name:\"{name}\"){{defaultBranchRef{{name target{{...on Commit{{oid url messageHeadline associatedPullRequests(first:1){{nodes{{number}}}} statusCheckRollup{{state contexts(first:100){{totalCount nodes{{__typename ...on CheckRun{{name status conclusion startedAt completedAt detailsUrl checkSuite{{workflowRun{{workflow{{name}}}}}}}} ...on StatusContext{{context state createdAt targetUrl}}}}}}}}}}}}}}}}"
            )
        };
        assert_eq!(
            got,
            format!(
                "query{{rateLimit{{cost remaining resetAt}} {} {}}}",
                repo("r0", "o", "a"),
                repo("r1", "o2", "b.c")
            )
        );
    }

    #[test]
    fn red_checks_by_repo_with_aliases_following_the_valid_slugs() {
        let reply = json!({"data": {
            "r0": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": {"contexts": {"nodes": [
                {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "StatusContext", "context": "ci/deploy", "state": "ERROR"},
            ]}}}}},
            "r1": null,
            "r2": {"defaultBranchRef": {"name": "trunk", "target": {"statusCheckRollup": {"contexts": null}}}},
            "r3": {"defaultBranchRef": {"name": "main", "target": {"statusCheckRollup": null}}},
        }})
        .to_string();
        let got = parse_main_red(
            BOTS,
            &reply,
            &slugs(&["o/a", "bad", "o/b", "o/c", "o/d", "o/e"]),
        )
        .unwrap_or_default();
        assert_eq!(
            got,
            BTreeMap::from([
                (
                    "o/a".to_owned(),
                    MainBreak {
                        branch: "main".into(),
                        failing: slugs(&["ci/deploy", "test"])
                    }
                ),
                (
                    "o/c".to_owned(),
                    MainBreak {
                        branch: "trunk".into(),
                        failing: vec![]
                    }
                ),
            ])
        );
    }

    #[test]
    fn bad_replies_are_named() {
        assert_eq!(
            parse_main_red(BOTS, "nope", &[]),
            Err(MainRedError::NotJson)
        );
        assert_eq!(parse_main_red(BOTS, "{}", &[]), Err(MainRedError::NoData));
        assert_eq!(
            parse_main_red(BOTS, r#"{"data":null}"#, &[]),
            Err(MainRedError::NoData)
        );
    }

    #[test]
    fn reading_asks_once_and_claims_nothing_when_github_fails() {
        assert_eq!(
            read_main_red(BOTS, &slugs(&["bad"]), |_| panic!("nothing to ask")),
            BTreeMap::new()
        );
        let mut asked = Vec::new();
        let got = read_main_red(BOTS, &slugs(&["o/a", "o/a"]), |query| {
            asked.push(query.to_owned());
            "error: HTTP 502".to_owned()
        });
        assert_eq!(got, BTreeMap::new());
        assert_eq!(asked, [main_red_query(&slugs(&["o/a"]))]);
    }
}
