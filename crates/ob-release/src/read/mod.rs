//! What is merged and not out: one GraphQL query part per repo, and the parse of its reply.
//!
//! The default branch's first-parent history is walked from its head back to the latest release's commit, so what
//! is listed is exactly what that commit does not hold.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ReleaseSection, ReleasedWhen};

/// A merged PR on the default branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Merge {
    pub pr: u64,
    pub title: String,
    pub url: String,
    pub branch: String,
    /// The first issue the PR closes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When it merged, in epoch milliseconds.
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    /// The latest release's name; none when the repo has released nothing.
    pub latest: Option<String>,
    /// Merged and not released, newest first.
    pub pending: Vec<Merge>,
    /// What the latest release added over the one before it.
    pub last: Vec<Merge>,
    /// There is more history than was read, so `pending` is a floor.
    pub more: bool,
}

struct Release<'reply> {
    name: String,
    commit: &'reply str,
}

/// The `repository` field of one repo, under `alias`. It also asks for the repo's `overbridge.yml`, as `file`.
#[must_use]
pub fn query_part(alias: &str, owner: &str, name: &str, config: &ReleaseSection) -> String {
    let releases = match config.released_when {
        ReleasedWhen::Tagged => {
            "refs(refPrefix: \"refs/tags/\", first: 30, orderBy: {field: TAG_COMMIT_DATE, direction: DESC}) \
             { nodes { name target { oid ... on Tag { target { oid } } } } }"
        }
        ReleasedWhen::Published => {
            "releases(first: 20, orderBy: {field: CREATED_AT, direction: DESC}) \
             { nodes { tagName isDraft isPrerelease tagCommit { oid } } }"
        }
        ReleasedWhen::Deployed => {
            "deployments(environments: [\"production\"], first: 20, orderBy: {field: CREATED_AT, direction: DESC}) \
             { nodes { commitOid latestStatus { state } } }"
        }
    };

    format!(
        "{alias}: repository(owner: {owner}, name: {name}) {{ {releases} \
         file: object(expression: \"HEAD:overbridge.yml\") {{ ... on Blob {{ text }} }} \
         defaultBranchRef {{ name target {{ ... on Commit {{ history(first: 100) {{ pageInfo {{ hasNextPage }} \
         nodes {{ oid parents(first: 1) {{ nodes {{ oid }} }} associatedPullRequests(first: 1) {{ nodes {{ \
         number title url headRefName baseRefName merged mergedAt mergedBy {{ login }} \
         closingIssuesReferences(first: 1) {{ nodes {{ number }} }} }} }} }} }} }} }} }} }}",
        owner = json!(owner),
        name = json!(name),
    )
}

/// Whether `name` matches `pattern`, where `*` is any text.
fn matches(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut tail: Vec<&str> = parts.collect();
    let Some(last) = tail.pop() else {
        return rest.is_empty();
    };

    for part in tail {
        let Some(found) = rest.find(part) else {
            return false;
        };
        rest = rest
            .get(found.saturating_add(part.len())..)
            .unwrap_or_default();
    }

    rest.ends_with(last)
}

fn text<'reply>(value: &'reply Value, pointer: &str) -> Option<&'reply str> {
    value.pointer(pointer)?.as_str()
}

/// The releases newest first, one per commit; none when the reply lacks the list.
fn releases<'reply>(repo: &'reply Value, config: &ReleaseSection) -> Option<Vec<Release<'reply>>> {
    let nodes = |field: &str| repo.pointer(&format!("/{field}/nodes"))?.as_array();
    let pattern = config.tag_pattern.as_str();
    let found: Vec<Release<'reply>> = match config.released_when {
        ReleasedWhen::Tagged => nodes("refs")?
            .iter()
            .filter_map(|tag| {
                let name = text(tag, "/name").filter(|name| matches(pattern, name))?;
                let commit =
                    text(tag, "/target/target/oid").or_else(|| text(tag, "/target/oid"))?;

                Some(Release {
                    name: name.to_owned(),
                    commit,
                })
            })
            .collect(),
        ReleasedWhen::Published => nodes("releases")?
            .iter()
            .filter(|release| {
                release["isDraft"] == json!(false) && release["isPrerelease"] == json!(false)
            })
            .filter_map(|release| {
                let name = text(release, "/tagName").filter(|name| matches(pattern, name))?;

                Some(Release {
                    name: name.to_owned(),
                    commit: text(release, "/tagCommit/oid")?,
                })
            })
            .collect(),
        ReleasedWhen::Deployed => nodes("deployments")?
            .iter()
            // a deployment a later one replaced reads INACTIVE, and it did succeed
            .filter(|deployment| {
                matches!(
                    text(deployment, "/latestStatus/state"),
                    Some("SUCCESS" | "INACTIVE")
                )
            })
            .filter_map(|deployment| {
                let commit = text(deployment, "/commitOid")?;

                Some(Release {
                    name: commit.chars().take(7).collect(),
                    commit,
                })
            })
            .collect(),
    };
    let mut seen = BTreeSet::new();

    Some(
        found
            .into_iter()
            .filter(|release| seen.insert(release.commit))
            .collect(),
    )
}

fn merge_of(commit: &Value, branch: &str) -> Option<Merge> {
    let pr = commit.pointer("/associatedPullRequests/nodes/0")?;

    if pr["merged"] != json!(true) || text(pr, "/baseRefName") != Some(branch) {
        return None;
    }

    Some(Merge {
        pr: pr["number"].as_u64()?,
        title: text(pr, "/title")?.to_owned(),
        url: text(pr, "/url")?.to_owned(),
        branch: text(pr, "/headRefName")?.to_owned(),
        closes: pr
            .pointer("/closingIssuesReferences/nodes/0/number")
            .and_then(Value::as_u64),
        by: text(pr, "/mergedBy/login").map(str::to_owned),
        at: ob_time::parse_utc(text(pr, "/mergedAt")?)?,
    })
}

/// Reads one repo's answer to [`query_part`]; none when it cannot say what is out, which is never "all of it".
#[must_use]
pub fn parse(repo: &Value, config: &ReleaseSection) -> Option<Read> {
    let branch = text(repo, "/defaultBranchRef/name")?;
    let history = repo.pointer("/defaultBranchRef/target/history")?;
    let nodes = history.get("nodes")?.as_array()?;
    let truncated = history.pointer("/pageInfo/hasNextPage")?.as_bool()?;
    let found = releases(repo, config)?;
    let by_oid: BTreeMap<&str, &Value> = nodes
        .iter()
        .filter_map(|node| Some((text(node, "/oid")?, node)))
        .collect();
    let chain = std::iter::successors(nodes.first(), |node| {
        by_oid.get(text(node, "/parents/nodes/0/oid")?).copied()
    });
    let latest = found.first();
    let previous = found.get(1);
    let mut seen = BTreeSet::new();
    let mut pending = Vec::new();
    let mut last = Vec::new();
    let mut released = false;

    for node in chain {
        let oid = text(node, "/oid");

        if previous.is_some_and(|previous| oid == Some(previous.commit)) {
            break;
        }

        released |= latest.is_some_and(|latest| oid == Some(latest.commit));
        let Some(merge) = merge_of(node, branch).filter(|merge| seen.insert(merge.pr)) else {
            continue;
        };

        match (released, previous) {
            (false, _) => pending.push(merge),
            (true, Some(_)) => last.push(merge),
            (true, None) => {}
        }
    }

    // a release the whole history does not hold was cut from another branch
    if latest.is_some() && !released && !truncated {
        return None;
    }

    Some(Read {
        latest: latest.map(|release| release.name.clone()),
        pending,
        last,
        more: !released && truncated,
    })
}

#[cfg(test)]
mod tests;
