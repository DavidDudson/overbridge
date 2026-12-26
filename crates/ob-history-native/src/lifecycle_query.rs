//! The PRs an export needs, read with one aliased GraphQL query per [`PER_QUERY`] of them.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Map, Value};

use crate::Gh;

/// Keeps one query within GitHub's node and time limits.
const PER_QUERY: usize = 25;

const FIELDS: &str = "url createdAt mergedAt state isDraft author{login} \
reviews(first:100){nodes{state submittedAt author{login}}} \
commits(first:100){nodes{commit{committedDate}}} \
head:commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){nodes{\
... on CheckRun{conclusion completedAt} ... on StatusContext{state}}}}}}} \
timelineItems(itemTypes:[READY_FOR_REVIEW_EVENT],first:20){nodes{... on ReadyForReviewEvent{createdAt}}}";

/// One PR as GitHub gave it, in the shape of `gh pr view --json`, with when it was marked ready.
pub(crate) struct Looked {
    pub(crate) raw: Map<String, Value>,
    pub(crate) ready: Vec<String>,
}

/// Each PR of `wanted` (`owner/name`, number) that could be read; the rest are absent.
pub(crate) fn read(gh: Gh<'_>, wanted: &BTreeSet<(String, u64)>) -> HashMap<(String, u64), Looked> {
    let prs: Vec<(&String, &str, &str, u64)> = wanted
        .iter()
        .filter_map(|(slug, number)| {
            let (owner, name) = slug.split_once('/')?;

            Some((slug, owner, name, *number))
        })
        .collect();

    prs.chunks(PER_QUERY)
        .flat_map(|chunk| {
            let reply = gh(&args(chunk).iter().map(String::as_str).collect::<Vec<_>>());
            let data: Value = reply
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();

            chunk
                .iter()
                .enumerate()
                .filter_map(move |(at, (slug, .., number))| {
                    let node = data.pointer(&format!("/data/p{at}/pullRequest"))?;

                    Some((((*slug).clone(), *number), looked(node.as_object()?)))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn args(chunk: &[(&String, &str, &str, u64)]) -> Vec<String> {
    let vars = (0..chunk.len())
        .map(|at| format!("$o{at}:String!,$n{at}:String!"))
        .collect::<Vec<_>>()
        .join(",");
    let fields = chunk
        .iter()
        .enumerate()
        .map(|(at, (.., number))| {
            format!(
                "p{at}:repository(owner:$o{at},name:$n{at}){{pullRequest(number:{number}){{{FIELDS}}}}}"
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "-f".to_owned(),
        format!("query=query({vars}){{{fields}}}"),
    ];

    for (at, (_, owner, name, _)) in chunk.iter().enumerate() {
        args.extend([
            "-f".to_owned(),
            format!("o{at}={owner}"),
            "-f".to_owned(),
            format!("n{at}={name}"),
        ]);
    }
    args
}

fn looked(node: &Map<String, Value>) -> Looked {
    let nodes = |field: &str| -> Vec<&Value> {
        node.get(field)
            .and_then(|field| field.get("nodes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .collect()
    };
    let checks: Vec<Value> = nodes("head")
        .iter()
        .filter_map(|head| {
            head.pointer("/commit/statusCheckRollup/contexts/nodes")?
                .as_array()
        })
        .flatten()
        .cloned()
        .collect();
    let commits: Vec<Value> = nodes("commits")
        .iter()
        .filter_map(|commit| commit.get("commit").cloned())
        .collect();
    let reviews: Vec<Value> = nodes("reviews").into_iter().cloned().collect();
    let ready = nodes("timelineItems")
        .iter()
        .filter_map(|event| event.get("createdAt")?.as_str().map(str::to_owned))
        .collect();
    let mut raw = node.clone();

    raw.insert("reviews".to_owned(), Value::Array(reviews));
    raw.insert("commits".to_owned(), Value::Array(commits));
    raw.insert("statusCheckRollup".to_owned(), Value::Array(checks));

    Looked { raw, ready }
}
