//! One `gh api graphql` call a repo: each item's PR, else whether its issue closed.

use std::fmt::Write as _;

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

const FIELDS: &str = "number state headRefOid isCrossRepository";

/// The query over `$owner` and `$name`; none when there is nothing to ask.
pub(crate) fn query(wanted: &[Wanted]) -> Option<String> {
    let mut body = String::new();

    for (at, item) in wanted.iter().enumerate() {
        if let Some(number) = item.pr {
            write!(body, " p{at}: pullRequest(number: {number}) {{ {FIELDS} }}")
                .unwrap_or_default();
            continue;
        }
        if let Some(branch) = &item.branch {
            let branch = Value::String(branch.clone());

            write!(
                body,
                " b{at}: pullRequests(headRefName: {branch}, first: 5, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ {FIELDS} }} }}"
            )
            .unwrap_or_default();
        }
        // a tracker whose ids are not numbers has no issue here
        if let Ok(number) = item.id.parse::<u64>() {
            write!(
                body,
                " s{at}: issue(number: {number}) {{ state stateReason }}"
            )
            .unwrap_or_default();
        }
    }

    (!body.is_empty()).then(|| {
        format!(
            "query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{{body} }} }}"
        )
    })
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
        head: found.get("headRefOid")?.as_str()?.to_owned(),
    })
}

/// What `reply` to [`query`] says of each item.
pub(crate) fn facts(wanted: &[Wanted], reply: &Value) -> Vec<(String, Fact)> {
    let repo = reply.pointer("/data/repository");
    let field = |alias: String| repo.and_then(|repo| repo.get(alias));

    wanted
        .iter()
        .enumerate()
        .filter_map(|(at, item)| {
            let by_number = field(format!("p{at}")).and_then(pr_fact);
            // a fork's branch may share the name
            let by_branch = || {
                field(format!("b{at}"))?
                    .get("nodes")?
                    .as_array()?
                    .iter()
                    .filter(|node| node.get("isCrossRepository") != Some(&Value::Bool(true)))
                    .find_map(pr_fact)
            };
            let by_issue = || {
                let issue = field(format!("s{at}"))?;
                let reason = issue.get("stateReason").and_then(Value::as_str);

                (issue.get("state")?.as_str()? == "CLOSED").then(|| Fact::IssueClosed {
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
    #[case::number(Some("b"), Some(9), &["p0: pullRequest(number: 9)"])]
    #[case::branch(Some("a\"b"), None, &["b0: pullRequests(headRefName: \"a\\\"b\"", "s0: issue(number: 4)"])]
    #[case::not_started(None, None, &["s0: issue(number: 4)"])]
    fn asks_for_what_it_knows(
        #[case] branch: Option<&str>,
        #[case] pr: Option<u64>,
        #[case] parts: &[&str],
    ) {
        let query = query(&wanted(branch, pr)).unwrap_or_default();

        for part in parts {
            assert!(query.contains(part), "{query}");
        }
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
    #[case::by_number(json!({"p0": node("OPEN", false)}), Some(open()))]
    #[case::by_branch(json!({"b0": {"nodes": [node("OPEN", false)]}}), Some(open()))]
    #[case::a_forks_branch_is_not_ours(json!({"b0": {"nodes": [node("OPEN", true)]}}), None)]
    #[case::closed_issue(
        json!({"b0": {"nodes": []}, "s0": {"state": "CLOSED", "stateReason": "COMPLETED"}}),
        Some(Fact::IssueClosed { completed: true })
    )]
    #[case::open_issue(json!({"s0": {"state": "OPEN"}}), None)]
    fn reads_the_reply(#[case] repository: Value, #[case] want: Option<Fact>) {
        let reply = json!({"data": {"repository": repository}});
        let found = facts(&wanted(Some("b"), None), &reply);

        assert_eq!(found.into_iter().map(|(_key, fact)| fact).next(), want);
    }
}
