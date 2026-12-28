use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

use super::{matches, parse};
use crate::{ReleaseSection, ReleasedWhen};

fn commit(oid: &str, parent: &str, pr: Option<u64>) -> Value {
    let prs: Vec<Value> = pr
        .map(|number| {
            json!({
                "number": number, "title": "t", "url": "u", "headRefName": "feat/1-x", "baseRefName": "main",
                "merged": true, "mergedAt": "2026-01-02T03:04:05Z", "mergedBy": {"login": "sam"},
            })
        })
        .into_iter()
        .collect();

    json!({"oid": oid, "parents": {"nodes": [{"oid": parent}]}, "associatedPullRequests": {"nodes": prs}})
}

fn reply(releases: &[(&str, &str)], truncated: bool) -> Value {
    let releases: Vec<Value> = releases
        .iter()
        .map(|(tag, oid)| {
            json!({"tagName": tag, "isDraft": false, "isPrerelease": false, "tagCommit": {"oid": oid}})
        })
        .collect();

    json!({
        "releases": {"nodes": releases},
        "defaultBranchRef": {"name": "main", "target": {"history": {
            "pageInfo": {"hasNextPage": truncated},
            "nodes": [
                commit("d", "c", Some(4)),
                commit("side", "c", Some(9)),
                commit("c", "b", None),
                commit("b", "a", Some(2)),
                commit("a", "z", Some(1)),
            ],
        }}},
    })
}

type Shown = (Option<String>, Vec<u64>, Vec<u64>, bool);

fn shown(reply: &Value) -> Option<Shown> {
    parse(reply, &ReleaseSection::default()).map(|read| {
        (
            read.latest,
            read.pending.iter().map(|merge| merge.pr).collect(),
            read.last.iter().map(|merge| merge.pr).collect(),
            read.more,
        )
    })
}

#[rstest]
#[case::since_the_latest(&[("v2", "b"), ("v1", "a")], false, Some((Some("v2".to_owned()), vec![4], vec![2], false)))]
#[case::all_out(&[("v2", "d")], false, Some((Some("v2".to_owned()), vec![], vec![], false)))]
#[case::never_released(&[], false, Some((None, vec![4, 2, 1], vec![], false)))]
#[case::other_tags_are_not_releases(&[("nightly", "d"), ("v1", "a")], false, Some((Some("v1".to_owned()), vec![4, 2], vec![], false)))]
#[case::older_than_the_history(&[("v0", "y")], true, Some((Some("v0".to_owned()), vec![4, 2, 1], vec![], true)))]
#[case::cut_from_another_branch(&[("v3", "elsewhere")], false, None)]
#[case::backport_over_an_older_release(&[("v3", "elsewhere"), ("v2", "b")], true, None)]
#[case::rolled_back(&[("v1", "a"), ("v2", "b")], false, Some((Some("v1".to_owned()), vec![4, 2], vec![], false)))]
fn lists_what_the_latest_release_lacks(
    #[case] releases: &[(&str, &str)],
    #[case] truncated: bool,
    #[case] expected: Option<Shown>,
) {
    assert_eq!(shown(&reply(releases, truncated)), expected);
}

#[rstest]
#[case::full_page_of_other_tags(json!({
    "releases": {"pageInfo": {"hasNextPage": true}, "nodes": []},
    "defaultBranchRef": reply(&[], false)["defaultBranchRef"],
}))]
#[case::no_release_list(json!({"defaultBranchRef": reply(&[], false)["defaultBranchRef"]}))]
#[case::no_history(json!({"releases": {"nodes": []}, "defaultBranchRef": null}))]
#[case::no_such_repo(Value::Null)]
fn a_reply_missing_a_part_says_nothing(#[case] reply: Value) {
    assert_eq!(shown(&reply), None);
}

#[rstest]
#[case::tagged(
    ReleasedWhen::Tagged,
    json!({"refs": {"nodes": [{"name": "v2", "target": {"oid": "tag", "target": {"oid": "b"}}}]}}),
    "v2"
)]
#[case::deployed(
    ReleasedWhen::Deployed,
    json!({"deployments": {"nodes": [
        {"commitOid": "d", "latestStatus": {"state": "FAILURE"}},
        {"commitOid": "b", "latestStatus": {"state": "INACTIVE"}},
    ]}}),
    "b"
)]
fn each_way_of_releasing_reads_its_own_list(
    #[case] released_when: ReleasedWhen,
    #[case] mut list: Value,
    #[case] latest: &str,
) {
    let config = ReleaseSection {
        released_when,
        ..ReleaseSection::default()
    };
    list["defaultBranchRef"] = reply(&[], false)["defaultBranchRef"].clone();
    let read = parse(&list, &config).map(|read| (read.latest, read.pending.len()));

    assert_eq!(read, Some((Some(latest.to_owned()), 1)));
}

#[rstest]
#[case("v*", "v1.2", true)]
#[case("v*", "1.2", false)]
#[case("release-*-prod", "release-4-prod", true)]
#[case("release-*-prod", "release-4-dev", false)]
#[case("stable", "stable-2", false)]
fn a_star_is_any_text(#[case] pattern: &str, #[case] name: &str, #[case] expected: bool) {
    assert_eq!(matches(pattern, name), expected);
}
