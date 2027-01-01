//! One light read a repo: each item's PR, else whether its issue closed.

use std::collections::BTreeSet;

use ob_armada::{Fact, PrState};
use serde_json::Value;

/// What to ask about one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) key: String,
    pub(crate) id: String,
    pub(crate) branch: Option<String>,
    pub(crate) pr: Option<u64>,
}

/// The numbers and branches a light read is asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) numbers: Vec<u64>,
    pub(crate) branches: Vec<String>,
}

/// A tracker whose ids are not numbers has no issue here.
fn issue_of(item: &Wanted) -> Option<u64> {
    ob_tickets::github::issue_number(&item.id)
}

/// What to read for `wanted`: a known PR alone, else the branch's PRs and the issue.
pub(crate) fn asked(wanted: &[Wanted]) -> Asked {
    let numbers = wanted
        .iter()
        .filter_map(|item| item.pr.or_else(|| issue_of(item)))
        .collect::<BTreeSet<_>>();
    let branches = wanted
        .iter()
        .filter(|item| item.pr.is_none())
        .filter_map(|item| item.branch.clone())
        .collect::<BTreeSet<_>>();

    Asked {
        numbers: numbers.into_iter().collect(),
        branches: branches.into_iter().collect(),
    }
}

fn pr_fact(found: &Value) -> Option<Fact> {
    let state = match found.get("state")?.as_str()? {
        "OPEN" => PrState::Open,
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ => return None,
    };

    Some(Fact::Pr {
        number: found.get("number")?.as_u64()?,
        state,
        // an issue has no head, so it is never taken for a PR
        head: found.get("headRefOid")?.as_str()?.to_owned(),
    })
}

/// The PRs of `repository`, by number or by branch.
fn prs(repository: &Value) -> impl Iterator<Item = &Value> {
    repository
        .as_object()
        .into_iter()
        .flat_map(serde_json::Map::values)
        .flat_map(|found| {
            found
                .get("nodes")
                .and_then(Value::as_array)
                .map_or_else(|| std::slice::from_ref(found), Vec::as_slice)
        })
}

/// Where a merged PR went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Merge {
    pub(crate) base: String,
    /// The commit the merge left on `base`.
    pub(crate) commit: String,
}

fn merge_of(pull: &Value) -> Option<Merge> {
    Some(Merge {
        base: pull.get("baseRefName")?.as_str()?.to_owned(),
        commit: pull.get("mergeCommit")?.get("oid")?.as_str()?.to_owned(),
    })
}

/// Where the merged PR `number` of `repository` went.
pub(crate) fn merged(repository: &Value, number: u64) -> Option<Merge> {
    prs(repository)
        .find(|pull| pull.get("number").and_then(Value::as_u64) == Some(number))
        .and_then(merge_of)
}

/// A merged PR of a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Carrier {
    pub(crate) number: u64,
    pub(crate) head: String,
    pub(crate) merge: Merge,
}

/// The most PRs the light read gives of one branch.
const PER_BRANCH: usize = 5;

/// Whether a branch may still carry a change (it has an open PR, or more PRs than were read), and its merged ones.
pub(crate) fn carriers(repository: &Value) -> (bool, Vec<Carrier>) {
    let cut = prs(repository).count() >= PER_BRANCH;
    let ours =
        || prs(repository).filter(|pull| pull.get("isCrossRepository") != Some(&Value::Bool(true)));
    let open = ours().any(|pull| pull.get("state").and_then(Value::as_str) == Some("OPEN"));
    let merged = ours()
        .filter(|pull| pull.get("state").and_then(Value::as_str) == Some("MERGED"))
        .filter_map(|pull| {
            Some(Carrier {
                number: pull.get("number")?.as_u64()?,
                head: pull.get("headRefOid")?.as_str()?.to_owned(),
                merge: merge_of(pull)?,
            })
        })
        .collect();

    (open || cut, merged)
}

/// What the light read's `repository` says of each item.
pub(crate) fn facts(wanted: &[Wanted], repository: &Value) -> Vec<(String, Fact)> {
    let branches = asked(wanted).branches;
    let number = |number: u64| repository.get(format!("i{number}"));

    wanted
        .iter()
        .filter_map(|item| {
            let by_number = item.pr.and_then(number).and_then(pr_fact);
            // a fork's branch may share the name
            let by_branch = || {
                let index = branches.binary_search(item.branch.as_ref()?).ok()?;
                repository
                    .get(format!("h{index}"))?
                    .get("nodes")?
                    .as_array()?
                    .iter()
                    .filter(|node| node.get("isCrossRepository") != Some(&Value::Bool(true)))
                    .find_map(pr_fact)
            };
            let by_issue = || {
                let issue = number(issue_of(item).filter(|_| item.pr.is_none())?)?;
                let reason = issue.get("stateReason").and_then(Value::as_str);
                let is_issue = issue.get("__typename").and_then(Value::as_str) == Some("Issue");

                (is_issue && issue.get("state")?.as_str()? == "CLOSED").then(|| Fact::IssueClosed {
                    completed: reason != Some("NOT_PLANNED"),
                })
            };

            by_number
                .or_else(by_branch)
                .or_else(by_issue)
                .map(|fact| (item.key.clone(), fact))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn wanted(branch: Option<&str>, pr: Option<u64>) -> Vec<Wanted> {
        vec![Wanted {
            key: "app#4".to_owned(),
            id: "4".to_owned(),
            branch: branch.map(str::to_owned),
            pr,
        }]
    }

    #[rstest]
    #[case::known_pr(Some("b"), Some(9), &[9], &[])]
    #[case::branch(Some("b"), None, &[4], &["b"])]
    #[case::not_started(None, None, &[4], &[])]
    fn asks_for_what_it_knows(
        #[case] branch: Option<&str>,
        #[case] pr: Option<u64>,
        #[case] numbers: &[u64],
        #[case] branches: &[&str],
    ) {
        let got = asked(&wanted(branch, pr));

        assert_eq!(
            (got.numbers.as_slice(), got.branches),
            (
                numbers,
                branches.iter().map(|name| (*name).to_owned()).collect()
            )
        );
    }

    fn node(state: &str, fork: bool) -> Value {
        json!({"number": 9, "state": state, "headRefOid": "abc", "isCrossRepository": fork})
    }

    fn open() -> Fact {
        Fact::Pr {
            number: 9,
            state: PrState::Open,
            head: "abc".to_owned(),
        }
    }

    #[rstest]
    #[case::by_branch(json!({"h0": {"nodes": [node("OPEN", false)]}}), Some(open()))]
    #[case::a_forks_branch_is_not_ours(json!({"h0": {"nodes": [node("OPEN", true)]}}), None)]
    #[case::closed_issue(
        json!({"h0": {"nodes": []}, "i4": {"__typename": "Issue", "state": "CLOSED", "stateReason": "COMPLETED"}}),
        Some(Fact::IssueClosed { completed: true })
    )]
    #[case::open_issue(json!({"i4": {"__typename": "Issue", "state": "OPEN"}}), None)]
    fn reads_the_reply(#[case] repository: Value, #[case] want: Option<Fact>) {
        let found = facts(&wanted(Some("b"), None), &repository);

        assert_eq!(found.into_iter().map(|(_key, fact)| fact).next(), want);
    }

    #[test]
    fn a_known_pr_is_read_by_its_number() {
        let found = facts(
            &wanted(Some("b"), Some(9)),
            &json!({"i9": node("OPEN", false)}),
        );

        assert_eq!(found, [("app#4".to_owned(), open())]);
    }
}
