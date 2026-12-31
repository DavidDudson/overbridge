//! Each release style, from a recorded reply.

use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

use super::parse;
use crate::ReleaseSection;
use crate::steps::{StepKind, StepState};

fn suite(path: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "status": status, "conclusion": conclusion, "checkRuns": {"totalCount": 1},
        "passed": {"totalCount": 0},
        "workflowRun": {"createdAt": "2026-12-29T07:11:00Z", "file": {"path": path}},
    })
}

fn ci(status: &str, conclusion: Option<&str>) -> Value {
    suite(".github/workflows/ci.yml", status, conclusion)
}

fn release(status: &str, conclusion: Option<&str>) -> Value {
    suite(".github/workflows/release.yml", status, conclusion)
}

/// A release run stopped for approval after its build job passed.
fn built_and_waiting() -> Value {
    let mut suite = release("WAITING", None);
    suite["passed"] = json!({"totalCount": 1});
    suite
}

/// An app that never runs leaves one of these on every commit.
fn idle_app() -> Value {
    json!({"status": "QUEUED", "conclusion": null, "checkRuns": {"totalCount": 0}, "workflowRun": null})
}

/// One PR merged since `v1`, with `suites` on the head.
fn reply(suites: &[Value], tags: &[(&str, &str)], shipped: &[(&str, &str, &str)]) -> Value {
    let commit = |oid: &str| json!({"oid": oid, "status": null, "checkSuites": {"nodes": suites}});
    let tags: Vec<Value> = tags
        .iter()
        .map(|(name, oid)| json!({"name": name, "target": {"oid": "tag", "target": commit(oid)}}))
        .collect();
    let deployed_to = |asked: &str| -> Vec<Value> {
        shipped
            .iter()
            .filter(|(environment, _, _)| *environment == asked)
            .map(|(_, oid, state)| json!({"commitOid": oid, "latestStatus": {"state": state}}))
            .collect()
    };

    json!({
        "releases": {"nodes": [{"tagName": "v1", "isDraft": false, "isPrerelease": false,
                                "tagCommit": {"oid": "a"}}]},
        "recent": {"nodes": tags},
        "live": {"nodes": deployed_to("production")},
        "staged": {"nodes": deployed_to("staging")},
        "head": {"target": commit("b")},
        "defaultBranchRef": {"name": "main", "target": {"history": {
            "pageInfo": {"hasNextPage": false},
            "nodes": [
                {"oid": "b", "parents": {"nodes": [{"oid": "a"}]}, "associatedPullRequests": {"nodes": [{
                    "number": 2, "title": "t", "url": "u", "headRefName": "x", "baseRefName": "main",
                    "merged": true, "mergedAt": "2026-01-02T03:04:05Z", "mergedBy": {"login": "sam"},
                }]}},
                {"oid": "a", "parents": {"nodes": []}, "associatedPullRequests": {"nodes": []}},
            ],
        }}},
    })
}

use StepKind::{Approval, Build, Ci, Merged, Production, Staging, Tag};
use StepState::{Done, Failed, NotReached, Running, Waiting};

#[rstest]
#[case::ci_tags_it_deploying_to_staging(
    json!({"start": "ci-tags", "workflow": "release.yml", "staging-environment": "staging",
           "ask-before-production": false}),
    reply(
        &[ci("COMPLETED", Some("SUCCESS")), release("IN_PROGRESS", None)],
        &[("v2", "b")],
        &[("staging", "b", "IN_PROGRESS")],
    ),
    &[(Merged, Done), (Ci, Done), (Tag, Done), (Build, Done), (Staging, Running), (Production, NotReached)],
)]
#[case::you_approve_it(
    json!({"start": "ci-tags", "workflow": "release.yml"}),
    reply(&[ci("COMPLETED", Some("SUCCESS")), built_and_waiting()], &[("v2", "b")], &[]),
    &[(Merged, Done), (Ci, Done), (Tag, Done), (Build, Done), (Approval, Waiting), (Production, NotReached)],
)]
#[case::approval_before_any_job_has_passed(
    json!({"start": "ci-tags", "workflow": "release.yml"}),
    reply(&[release("WAITING", None)], &[("v2", "b")], &[]),
    &[(Merged, Done), (Ci, NotReached), (Tag, Done), (Build, NotReached), (Approval, Waiting), (Production, NotReached)],
)]
#[case::approved_and_live(
    json!({"start": "ci-tags", "workflow": "release.yml"}),
    reply(&[release("COMPLETED", Some("SUCCESS"))], &[("v2", "b")], &[("production", "b", "SUCCESS")]),
    &[(Merged, Done), (Ci, NotReached), (Tag, Done), (Build, Done), (Approval, Done), (Production, Done)],
)]
#[case::tag_by_hand_before_the_tag(
    json!({"start": "push-tag", "workflow": "release.yml", "ask-before-production": false}),
    reply(&[ci("COMPLETED", Some("FAILURE")), idle_app()], &[("v1", "a")], &[("production", "a", "SUCCESS")]),
    &[(Merged, Done), (Ci, Failed), (Tag, NotReached), (Build, NotReached), (Production, NotReached)],
)]
#[case::a_run_that_tagged_nothing(
    json!({"start": "ci-tags", "workflow": "release.yml", "ask-before-production": false}),
    reply(&[ci("IN_PROGRESS", None), release("COMPLETED", Some("SUCCESS"))], &[("nightly", "b")], &[]),
    &[(Merged, Done), (Ci, Running), (Tag, NotReached), (Build, NotReached), (Production, NotReached)],
)]
#[case::every_merge(
    json!({"start": "every-merge", "workflow": "release.yml", "ask-before-production": false}),
    reply(&[ci("COMPLETED", Some("SUCCESS")), release("IN_PROGRESS", None)], &[], &[]),
    &[(Merged, Done), (Ci, Done), (Production, Running)],
)]
#[case::every_merge_still_on_staging(
    json!({"start": "every-merge", "workflow": "release.yml", "staging-environment": "staging",
           "ask-before-production": false}),
    reply(&[release("COMPLETED", Some("SUCCESS"))], &[], &[("staging", "b", "SUCCESS")]),
    &[(Merged, Done), (Ci, NotReached), (Staging, Done), (Production, NotReached)],
)]
#[case::a_run_that_failed_after_staging(
    json!({"start": "ci-tags", "workflow": "release.yml", "staging-environment": "staging",
           "ask-before-production": false}),
    reply(&[release("COMPLETED", Some("FAILURE"))], &[("v2", "b")], &[("staging", "b", "SUCCESS")]),
    &[(Merged, Done), (Ci, NotReached), (Tag, Done), (Build, Done), (Staging, Done), (Production, Failed)],
)]
#[case::you_approve_the_plan(
    json!({"start": "every-merge", "workflow": "release.yml"}),
    reply(&[release("WAITING", None)], &[], &[]),
    &[(Merged, Done), (Ci, NotReached), (Approval, Waiting), (Production, NotReached)],
)]
#[case::no_evidence_at_all(
    json!({"start": "ci-tags", "workflow": "release.yml", "staging-environment": "staging"}),
    reply(&[], &[], &[]),
    &[(Merged, Done), (Ci, NotReached), (Tag, NotReached), (Build, NotReached), (Approval, NotReached),
      (Staging, NotReached), (Production, NotReached)],
)]
fn each_release_style_shows_only_what_the_reply_proves(
    #[case] block: Value,
    #[case] reply: Value,
    #[case] expected: &[(StepKind, StepState)],
) {
    let config: ReleaseSection = serde_json::from_value(block).expect("release block");
    let shown: Option<Vec<(StepKind, StepState)>> = parse(&reply, &config).map(|read| {
        read.steps
            .iter()
            .map(|step| (step.kind, step.state))
            .collect()
    });

    assert_eq!(shown.as_deref(), Some(expected));
}

#[test]
fn a_merge_after_the_tag_is_not_one_its_steps_describe() {
    let mut reply = reply(&[], &[("v2", "b")], &[]);
    let history = &mut reply["defaultBranchRef"]["target"]["history"]["nodes"];
    let mut newer = history[0].clone();
    newer["oid"] = json!("c");
    newer["parents"] = json!({"nodes": [{"oid": "b"}]});
    newer["associatedPullRequests"]["nodes"][0]["number"] = json!(3);
    *history = json!([newer, history[0], history[1]]);
    let config: ReleaseSection =
        serde_json::from_value(json!({"start": "ci-tags"})).expect("release block");

    let pending: Option<Vec<(u64, bool)>> = parse(&reply, &config).map(|read| {
        read.pending
            .iter()
            .map(|merge| (merge.pr, merge.after_steps))
            .collect()
    });

    assert_eq!(pending, Some(vec![(3, true), (2, false)]));
}
