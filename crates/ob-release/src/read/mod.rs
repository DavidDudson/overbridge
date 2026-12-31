//! What is merged and not out: one GraphQL query part per repo, and the parse of its reply.
//!
//! The default branch's first-parent history is walked from its head back to the latest release's commit, so what
//! is listed is exactly what that commit does not hold.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::steps::{Evidence, Step, steps};
use crate::{ReleaseSection, ReleasedWhen, Start};

mod evidence;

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
    /// Merged after the commit the steps describe, so they do not hold it.
    #[serde(default)]
    pub after_steps: bool,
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
    /// The steps the pending merges take to release, in order; empty when nothing is pending.
    pub steps: Vec<Step>,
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
             { pageInfo { hasNextPage } nodes { name target { oid ... on Tag { target { oid } } } } }"
        }
        ReleasedWhen::Published => {
            "releases(first: 20, orderBy: {field: CREATED_AT, direction: DESC}) \
             { pageInfo { hasNextPage } nodes { tagName isDraft isPrerelease tagCommit { oid } } }"
        }
        ReleasedWhen::Deployed => &format!(
            "deployments(environments: [{}], first: 20, orderBy: {{field: CREATED_AT, direction: DESC}}) \
             {{ pageInfo {{ hasNextPage }} nodes {{ commitOid latestStatus {{ state }} }} }}",
            json!(config.production_environment),
        ),
    };

    let commit = evidence::COMMIT_FIELDS;
    let tags = if config.start == Some(Start::EveryMerge) {
        String::new()
    } else {
        let prefix = json!(
            config
                .tag_pattern
                .split(['*', '?', '['])
                .next()
                .unwrap_or_default()
        );
        format!(
            "recent: refs(refPrefix: \"refs/tags/\", query: {prefix}, first: 10, \
             orderBy: {{field: TAG_COMMIT_DATE, direction: DESC}}) {{ nodes {{ name target {{ oid \
             ... on Commit {{ {commit} }} ... on Tag {{ target {{ ... on Commit {{ {commit} }} }} }} }} }} }} "
        )
    };
    let deployments = |field: &str, environment: &str| {
        format!(
            "{field}: deployments(environments: [{}], first: 20, \
             orderBy: {{field: CREATED_AT, direction: DESC}}) \
             {{ nodes {{ commitOid latestStatus {{ state }} }} }} ",
            json!(environment),
        )
    };
    let shipped = [
        Some(deployments("live", &config.production_environment)),
        config
            .staging_environment
            .as_deref()
            .map(|environment| deployments("staged", environment)),
    ]
    .into_iter()
    .flatten()
    .collect::<String>();

    format!(
        "{alias}: repository(owner: {owner}, name: {name}) {{ {releases} {tags}{shipped}\
         head: defaultBranchRef {{ target {{ ... on Commit {{ {commit} }} }} }} \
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

/// One listed tag, release or deployment, if it released something.
fn release_of<'reply>(
    node: &'reply Value,
    released_when: ReleasedWhen,
    pattern: &str,
) -> Option<Release<'reply>> {
    let (name, commit) = match released_when {
        ReleasedWhen::Tagged => {
            let name = text(node, "/name").filter(|name| matches(pattern, name))?;
            let commit = text(node, "/target/target/oid").or_else(|| text(node, "/target/oid"))?;

            (name.to_owned(), commit)
        }
        ReleasedWhen::Published => {
            if node["isDraft"] != json!(false) || node["isPrerelease"] != json!(false) {
                return None;
            }
            let name = text(node, "/tagName").filter(|name| matches(pattern, name))?;

            (name.to_owned(), text(node, "/tagCommit/oid")?)
        }
        ReleasedWhen::Deployed => {
            // a deployment a later one replaced reads INACTIVE, and it did succeed
            if !matches!(
                text(node, "/latestStatus/state"),
                Some("SUCCESS" | "INACTIVE")
            ) {
                return None;
            }
            let commit = text(node, "/commitOid")?;

            (commit.chars().take(7).collect(), commit)
        }
    };

    Some(Release { name, commit })
}

/// The releases newest first, one per commit; none when the reply lacks the list.
fn releases<'reply>(repo: &'reply Value, config: &ReleaseSection) -> Option<Vec<Release<'reply>>> {
    let nodes = |field: &str| {
        let list = repo.get(field)?;
        let cut = list.pointer("/pageInfo/hasNextPage") == Some(&json!(true));

        list.get("nodes")?.as_array().map(|nodes| (nodes, cut))
    };
    let pattern = config.tag_pattern.as_str();
    let field = match config.released_when {
        ReleasedWhen::Tagged => "refs",
        ReleasedWhen::Published => "releases",
        ReleasedWhen::Deployed => "deployments",
    };
    let (listed, cut) = nodes(field)?;
    let found: Vec<Release<'reply>> = listed
        .iter()
        .filter_map(|node| release_of(node, config.released_when, pattern))
        .collect();

    // a full page with no match says nothing about older ones
    if found.is_empty() && cut {
        return None;
    }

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
        after_steps: false,
    })
}

/// The newest release tag among `ahead` and its commit: the one being released.
fn tagged_ahead<'reply>(
    repo: &'reply Value,
    config: &ReleaseSection,
    ahead: &BTreeSet<&str>,
) -> Option<(&'reply str, &'reply Value)> {
    repo.pointer("/recent/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let name = text(node, "/name").filter(|name| matches(&config.tag_pattern, name))?;
            let commit = node
                .pointer("/target/target")
                .or_else(|| node.get("target"))?;

            Some((name, commit))
        })
        .find(|(_, commit)| text(commit, "/oid").is_some_and(|oid| ahead.contains(oid)))
}

/// The evidence for the commit being released: the newest release tag among `ahead`, else the head.
fn evidence_of(
    repo: &Value,
    config: &ReleaseSection,
    ahead: &BTreeSet<&str>,
    (merged, more): (usize, bool),
) -> Evidence {
    let tagged = tagged_ahead(repo, config, ahead);
    let Some(commit) = tagged
        .map(|(_, commit)| commit)
        .or_else(|| repo.pointer("/head/target"))
    else {
        return Evidence {
            merged,
            more,
            ..Evidence::default()
        };
    };
    let oid = text(commit, "/oid").unwrap_or_default();
    Evidence {
        merged,
        more,
        tag: tagged.map(|(name, _)| name.to_owned()),
        ci: evidence::ci(commit, config),
        run: evidence::run(commit, config),
        passed: evidence::passed(commit, config),
        staging: evidence::deployment(repo, "staged", oid),
        production: evidence::deployment(repo, "live", oid),
    }
}

fn steps_to_release(
    repo: &Value,
    config: &ReleaseSection,
    ahead: &BTreeSet<&str>,
    (merged, more): (usize, bool),
) -> Vec<Step> {
    if merged == 0 {
        return Vec::new();
    }

    steps(config, &evidence_of(repo, config, ahead, (merged, more)))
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
    let mut ahead = BTreeSet::new();
    let mut released = false;
    let mut reached = false;

    let chained: BTreeSet<&str> = chain
        .clone()
        .filter_map(|node| text(node, "/oid"))
        .collect();

    for node in chain.clone() {
        let oid = text(node, "/oid");

        released |= latest.is_some_and(|latest| oid == Some(latest.commit));
        // a rollback leaves the release before newer than the latest, so it ends the walk only past it
        if released && previous.is_some_and(|previous| oid == Some(previous.commit)) {
            reached = true;
            break;
        }
        if !released {
            ahead.extend(oid);
        }
        let Some(merge) = merge_of(node, branch).filter(|merge| seen.insert(merge.pr)) else {
            continue;
        };

        match (released, previous) {
            (false, _) => pending.push(merge),
            (true, Some(_)) => last.push(merge),
            (true, None) => {}
        }
    }

    // cut from another branch: the whole history lacks it, or holds an earlier release
    let off_chain = !truncated || found.iter().any(|release| chained.contains(release.commit));
    if latest.is_some() && !released && off_chain {
        return None;
    }
    // without the release before it, what the latest added has no end
    if previous.is_some() && !reached {
        last.clear();
    }

    let more = !released && truncated;
    let steps = steps_to_release(repo, config, &ahead, (pending.len(), more));
    // the chain runs newest first, so what comes before the tag's commit merged after it
    let after: BTreeSet<u64> =
        tagged_ahead(repo, config, &ahead).map_or_else(BTreeSet::new, |(_, tag)| {
            chain
                .clone()
                .take_while(|node| text(node, "/oid") != text(tag, "/oid"))
                .filter_map(|node| Some(merge_of(node, branch)?.pr))
                .collect()
        });
    let pending = pending
        .into_iter()
        .map(|merge| Merge {
            after_steps: after.contains(&merge.pr),
            ..merge
        })
        .collect();

    Some(Read {
        latest: latest.map(|release| release.name.clone()),
        pending,
        last,
        more,
        steps,
    })
}

#[cfg(test)]
mod steps_tests;
#[cfg(test)]
mod tests;
