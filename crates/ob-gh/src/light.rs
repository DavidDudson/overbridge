//! The light read pollers ask: state, head, mergeability and check rollup by number, and the PRs of a branch. Its
//! rows are not full items, so they never enter the item store.

use std::fmt::Write as _;

use serde_json::{Map, Value};

use crate::item::GhItem;
use crate::query::{ITEMS_PER_QUERY, map_item, repo_node};

/// PRs read of each branch, newest first.
const PER_BRANCH: usize = 5;
const PR: &str = "number state headRefOid baseRefName mergeCommit{oid} isCrossRepository mergeable commits(last:1){nodes{commit{statusCheckRollup{state}}}}";

/// The queries for `numbers` (`i<number>`) and `branches` (`h<index>`) over `$owner` and `$name`.
#[must_use]
pub fn build_light_queries(numbers: &[u64], branches: &[String]) -> Vec<String> {
    let by_number = numbers.iter().map(|number| {
        format!(
            "i{number}:issueOrPullRequest(number:{number}){{__typename ...on Issue{{number state stateReason closedByPullRequestsReferences(first:10,includeClosedPrs:true){{nodes{{number state}}}}}} ...on PullRequest{{{PR}}}}}"
        )
    });
    let by_branch = branches.iter().enumerate().map(|(index, branch)| {
        let branch = Value::String(branch.clone());

        format!(
            "h{index}:pullRequests(headRefName:{branch},first:{PER_BRANCH},orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{{PR}}}}}"
        )
    });
    let aliases = by_number.chain(by_branch).collect::<Vec<_>>();

    aliases
        .chunks(ITEMS_PER_QUERY)
        .map(|chunk| {
            let mut query = String::from(
                "query($owner:String!,$name:String!){rateLimit{cost remaining resetAt} repository(owner:$owner,name:$name){",
            );
            for alias in chunk {
                write!(query, " {alias}").unwrap_or_default();
            }
            query.push_str("}}");
            query
        })
        .collect()
}

/// The `repository` of one reply to [`build_light_queries`]: a number GitHub does not have is `null` there.
///
/// # Errors
/// The reply has no repository, or an alias failed for another reason than `NOT_FOUND`.
pub fn light_repository(reply: &Value) -> Result<Map<String, Value>, String> {
    let is_alias = |alias: &str| alias.starts_with(['i', 'h']);

    // a repository GitHub no longer has holds none of the numbers
    let vanished = reply
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| {
            errors.iter().any(|error| {
                error.get("type").and_then(Value::as_str) == Some("NOT_FOUND")
                    && error.get("path") == Some(&serde_json::json!(["repository"]))
            })
        });

    if vanished {
        return Ok(Map::new());
    }

    repo_node(reply, &is_alias).map(|(node, _)| node.as_object().cloned().unwrap_or_default())
}

/// Each of `numbers` as `repository` holds it: state, head, mergeability and checks only.
#[must_use]
pub fn light_items(repository: &Value, repo: &str, numbers: &[u64]) -> Vec<(u64, Option<GhItem>)> {
    numbers
        .iter()
        .map(|number| {
            let item = repository
                .get(format!("i{number}"))
                .filter(|node| node.is_object())
                .and_then(|node| map_item(node, repo))
                .map(|item| GhItem {
                    complete: false,
                    ..item
                });
            (*number, item)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_vanished_repository_reads_as_holding_nothing() {
        let reply = json!({"data": {"repository": null}, "errors": [
            {"type": "NOT_FOUND", "path": ["repository"], "message": "gone"}
        ]});

        assert_eq!(light_repository(&reply), Ok(Map::new()));
    }

    #[test]
    fn numbers_and_branches_are_asked_by_alias_with_the_cost() {
        let queries = build_light_queries(&[4], &["a\"b".to_owned()]);
        let [query] = queries.as_slice() else {
            panic!("{queries:?}")
        };

        for part in [
            "rateLimit{cost remaining resetAt}",
            "i4:issueOrPullRequest(number:4)",
            "h0:pullRequests(headRefName:\"a\\\"b\",first:5",
        ] {
            assert!(query.contains(part), "{query}");
        }
        assert!(!query.contains("reviewThreads"), "{query}");
    }

    #[test]
    fn a_long_read_is_split_into_queries() {
        let numbers: Vec<u64> = (1..=41).collect();

        assert_eq!(build_light_queries(&numbers, &[]).len(), 2);
    }

    #[test]
    fn an_item_carries_what_a_blocker_reads() {
        let repository = json!({
            "i4": {"__typename": "PullRequest", "number": 4, "state": "OPEN", "headRefOid": "abc",
                "mergeable": "CONFLICTING",
                "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "FAILURE"}}}]}},
            "i5": null,
        });

        let got = light_items(&repository, "o/r", &[4, 5]);

        let read: Vec<_> = got
            .iter()
            .map(|(number, item)| {
                let fields = item.as_ref().map(|item| {
                    (
                        item.state.as_str(),
                        item.head_sha.as_deref(),
                        item.mergeable.as_deref(),
                        item.checks.as_deref(),
                    )
                });
                (*number, fields)
            })
            .collect();
        assert_eq!(
            read,
            [
                (
                    4,
                    Some(("OPEN", Some("abc"), Some("CONFLICTING"), Some("FAILURE")))
                ),
                (5, None),
            ]
        );
    }
}
