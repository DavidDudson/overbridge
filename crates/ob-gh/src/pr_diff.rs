use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use ob_ids::RepoSlug;
use serde_json::Value;

use crate::client::{ClientConfig, GhClient, GhError, RestReply};
use crate::interdiff::interdiff;
use crate::rate::{RateGate, system_clock};

const DIFF: &str = "application/vnd.github.diff";

const KEPT: usize = 32;

/// The diffs last read, keyed by the commits they compare, so asking again costs only the read of the PR.
#[derive(Debug, Clone, Default)]
pub struct DiffCache(Arc<Mutex<VecDeque<(String, String)>>>);

impl DiffCache {
    fn get(&self, key: &str) -> Option<String> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter()
            .find(|(kept, _)| kept == key)
            .map(|(_, diff)| diff.clone())
    }

    fn put(&self, key: String, diff: &str) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|(kept, _)| *kept != key);
        held.push_front((key, diff.to_owned()));
        held.truncate(KEPT);
    }
}

fn ok(reply: RestReply) -> Result<String, GhError> {
    if reply.status == 200 {
        return Ok(reply.body);
    }
    Err(GhError::Http {
        status: reply.status,
        body: reply.body.chars().take(200).collect(),
    })
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the `# Errors` section is a comment, which needs approval"
)]
pub async fn open_pr_diff(
    client: &GhClient,
    cache: &DiffCache,
    repo: &str,
    number: u64,
    since: Option<&str>,
) -> Result<Option<String>, GhError> {
    let path = pull_path(repo, number)?;
    let pull = ok(client.rest_get(&path, &[], false).await?)?;
    let pull = serde_json::from_str::<Value>(&pull).unwrap_or_default();
    if pull.get("state").and_then(Value::as_str) != Some("open") {
        return Ok(None);
    }
    let target = Target {
        client,
        repo,
        path,
        fresh: false,
    };
    diff_at(&target, cache, &pull, since).await.map(Some)
}

fn pull_path(repo: &str, number: u64) -> Result<String, GhError> {
    if repo.parse::<RepoSlug>().is_err() {
        return Err(GhError::Transport(format!("not a repository: {repo}")));
    }
    Ok(format!("/repos/{repo}/pulls/{number}"))
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the `# Errors` section is a comment, which needs approval"
)]
pub async fn pr_diff(
    client: &GhClient,
    cache: &DiffCache,
    repo: &str,
    number: u64,
    fresh: bool,
) -> Result<String, GhError> {
    let path = pull_path(repo, number)?;
    let pull = ok(client.rest_get(&path, &[], fresh).await?)?;
    let pull = serde_json::from_str::<Value>(&pull).unwrap_or_default();
    let target = Target {
        client,
        repo,
        path,
        fresh,
    };
    diff_at(&target, cache, &pull, None).await
}

#[expect(
    clippy::missing_errors_doc,
    reason = "the `# Errors` section is a comment, which needs approval"
)]
pub async fn pr_diff_locally(repo: &str, number: u64, fresh: bool) -> Result<String, String> {
    let gate = Arc::new(RateGate::for_process(system_clock()));
    let client = GhClient::connect(ClientConfig::default(), gate)
        .await
        .map_err(|error| error.to_string())?;
    pr_diff(&client, &DiffCache::default(), repo, number, fresh)
        .await
        .map_err(|error| error.to_string())
}

struct Target<'a> {
    client: &'a GhClient,
    repo: &'a str,
    path: String,
    fresh: bool,
}

async fn diff_at(
    target: &Target<'_>,
    cache: &DiffCache,
    pull: &Value,
    since: Option<&str>,
) -> Result<String, GhError> {
    let Target {
        repo, path, fresh, ..
    } = target;
    let number = path.rsplit('/').next().unwrap_or_default();
    let commit = |pointer: &str| {
        pull.pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let (head, base) = (commit("/head/sha"), commit("/base/sha"));
    let key = (!head.is_empty() && !base.is_empty()).then(|| {
        format!(
            "{repo}#{number} {} {base}..{head}",
            since.unwrap_or_default()
        )
    });
    if let Some(kept) = key
        .as_deref()
        .filter(|_| !*fresh)
        .and_then(|key| cache.get(key))
    {
        return Ok(kept);
    }
    let diff = read_diff(target, (base, head), since).await?;
    if let Some(key) = key {
        cache.put(key, &diff);
    }
    Ok(diff)
}

async fn read_diff(
    target: &Target<'_>,
    (base, head): (&str, &str),
    since: Option<&str>,
) -> Result<String, GhError> {
    let Target {
        client,
        repo,
        path,
        fresh,
    } = target;
    let whole = ok(client.rest_get(path, &[("accept", DIFF)], *fresh).await?)?;
    let Some(since) = since else {
        return Ok(whole);
    };
    if !is_commit(since) || !is_commit(head) {
        return Err(GhError::Transport(format!("not a commit: {since}")));
    }
    let approved = compare(client, repo, base, since).await?;
    if is_rewritten(client, repo, since, head).await? {
        let moved = moved_base(client, repo, base, since).await?;
        return Ok(interdiff(&approved, &whole, &moved));
    }
    let new = compare(client, repo, since, head).await?;
    Ok(of_the_pr(&new, &whole, &approved))
}

async fn moved_base(
    client: &GhClient,
    repo: &str,
    base: &str,
    since: &str,
) -> Result<String, GhError> {
    let path = format!("/repos/{repo}/compare/{base}...{since}");
    let found = ok(client.rest_get(&path, &[], false).await?)?;
    let found = serde_json::from_str::<Value>(&found).unwrap_or_default();
    match found
        .pointer("/merge_base_commit/sha")
        .and_then(Value::as_str)
    {
        Some(fork) if fork != base && is_commit(fork) => compare(client, repo, fork, base).await,
        _ => Ok(String::new()),
    }
}

async fn is_rewritten(
    client: &GhClient,
    repo: &str,
    since: &str,
    head: &str,
) -> Result<bool, GhError> {
    let path = format!("/repos/{repo}/compare/{since}...{head}");
    let found = ok(client.rest_get(&path, &[], false).await?)?;
    let found = serde_json::from_str::<Value>(&found).unwrap_or_default();
    let status = found.get("status").and_then(Value::as_str);
    Ok(matches!(status, Some("diverged" | "behind")))
}

async fn compare(client: &GhClient, repo: &str, from: &str, to: &str) -> Result<String, GhError> {
    let path = format!("/repos/{repo}/compare/{from}...{to}");
    ok(client.rest_get(&path, &[("accept", DIFF)], false).await?)
}

fn is_commit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_ascii_hexdigit())
}

pub(crate) fn path_of(header: &str) -> Option<&str> {
    let names = header.strip_prefix("diff --git ")?.trim_end();
    let found = names
        .rsplit_once(" b/")
        .or_else(|| names.rsplit_once(" \"b/"));
    Some(found.map_or(names, |(_, path)| path.trim_end_matches('"')))
}

type Changes<'diff> = HashMap<&'diff str, HashSet<&'diff str>>;

fn changes(diff: &str) -> Changes<'_> {
    let mut found = Changes::new();
    let mut path = "";
    let mut in_hunk = false;
    for line in diff.lines() {
        if let Some(next) = path_of(line) {
            path = next;
            in_hunk = false;
            found.entry(path).or_default();
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && line.starts_with(['+', '-']) {
            found.entry(path).or_default().insert(line);
        }
    }
    found
}

fn is_the_prs(line: &str, path: &str, whole: &Changes<'_>, approved: &Changes<'_>) -> bool {
    let undone = match line.split_at_checked(1) {
        Some(("+", body)) => format!("-{body}"),
        Some(("-", body)) => format!("+{body}"),
        _ => return false,
    };
    let holds = |diff: &Changes<'_>, wanted: &str| {
        diff.get(path).is_some_and(|lines| lines.contains(wanted))
    };
    holds(whole, line) || holds(approved, &undone)
}

pub(crate) fn parts_of<'diff>(text: &'diff str, marker: &str) -> Vec<&'diff str> {
    let cuts: Vec<usize> = text
        .split_inclusive('\n')
        .scan(0_usize, |at, line| {
            let start = *at;
            *at = start.saturating_add(line.len());
            Some(line.starts_with(marker).then_some(start))
        })
        .flatten()
        .collect();
    let mut rest = text;
    let mut parts = Vec::new();
    for cut in cuts.into_iter().rev() {
        if let Some((before, part)) = rest.split_at_checked(cut) {
            parts.push(part);
            rest = before;
        }
    }
    parts.push(rest);
    parts.reverse();
    parts
}

fn of_the_pr(new: &str, whole: &str, approved: &str) -> String {
    let (whole, approved) = (changes(whole), changes(approved));
    parts_of(new, "diff --git ")
        .into_iter()
        .filter_map(|file| {
            let path = path_of(file.lines().next()?)?;
            if !whole.contains_key(path) && !approved.contains_key(path) {
                return None;
            }
            let parts = parts_of(file, "@@");
            let (header, hunks) = parts.split_first()?;
            let kept: String = hunks
                .iter()
                .filter(|hunk| {
                    hunk.lines()
                        .skip(1)
                        .any(|line| is_the_prs(line, path, &whole, &approved))
                })
                .copied()
                .collect();
            (hunks.is_empty() || !kept.is_empty()).then(|| format!("{header}{kept}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::client::Token;
    use crate::testkit::{Reply, Request, Stub};

    fn pulls(request: &Request) -> Reply {
        let diff = request.header("accept") == Some(DIFF);
        match (request.path.as_str(), diff) {
            ("/repos/acme/app/pulls/1" | "/repos/acme/app/pulls/3", false) => {
                Reply::json(200, r#"{"state":"open"}"#)
            }
            ("/repos/acme/app/pulls/1", true) => Reply::json(200, "diff --git a/x b/x\n"),
            ("/repos/acme/app/pulls/4", false) => Reply::json(
                200,
                r#"{"state":"open","head":{"sha":"b2"},"base":{"sha":"c3"}}"#,
            ),
            ("/repos/acme/app/pulls/4", true) => Reply::json(
                200,
                "diff --git a/x b/x\n@@ -1 +1,3 @@\n+one\n+two\n\
                 diff --git \"a/\\303\\251\" \"b/\\303\\251\"\n@@ -0,0 +1 @@\n+accent\n",
            ),
            ("/repos/acme/app/compare/c3...a1", false) => {
                Reply::json(200, r#"{"merge_base_commit":{"sha":"c3"}}"#)
            }
            ("/repos/acme/app/compare/c3...a1", true) => Reply::json(
                200,
                "diff --git a/x b/x\n@@ -1 +1,2 @@\n+one\n\
                 diff --git a/gone b/gone\n@@ -1 +1 @@\n+fix\n",
            ),
            ("/repos/acme/app/compare/a1...b2", false) => Reply::json(200, r#"{"status":"ahead"}"#),
            ("/repos/acme/app/compare/a1...b2", true) => Reply::json(
                200,
                "diff --git a/base b/base\n@@ -1 +1 @@\n+merged\n\
                 diff --git a/x b/x\n@@ -1 +1 @@\n+two\n@@ -9 +9 @@\n+merged\n\
                 diff --git \"a/\\303\\251\" \"b/\\303\\251\"\n@@ -0,0 +1 @@\n+accent\n\
                 diff --git a/gone b/gone\n@@ -1 +1 @@\n-fix\n",
            ),
            ("/repos/acme/app/pulls/5", false) => Reply::json(
                200,
                r#"{"state":"open","head":{"sha":"d4"},"base":{"sha":"c3"}}"#,
            ),
            ("/repos/acme/app/pulls/5" | "/repos/acme/app/compare/a1...d4", true) => Reply::json(
                200,
                "diff --git a/x b/x\n@@ -1 +1,3 @@\n keep\n+one\n+three\n",
            ),
            ("/repos/acme/app/compare/a1...d4", false) => {
                Reply::json(200, r#"{"status":"diverged"}"#)
            }
            ("/repos/acme/app/pulls/2", false) => Reply::json(200, r#"{"state":"closed"}"#),
            _ => Reply::json(406, "too large"),
        }
    }

    async fn read(repo: &str, number: u64) -> (Result<Option<String>, String>, usize) {
        read_since(repo, number, None).await
    }

    async fn read_since(
        repo: &str,
        number: u64,
        since: Option<&str>,
    ) -> (Result<Option<String>, String>, usize) {
        let stub = Stub::start(pulls).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = GhClient::connect(config, gate).await.unwrap();
        let found = open_pr_diff(&client, &DiffCache::default(), repo, number, since).await;
        (
            found.map_err(|error| error.to_string()),
            stub.requests().len(),
        )
    }

    #[tokio::test]
    async fn only_an_open_pr_has_a_diff() {
        assert_eq!(
            read("acme/app", 1).await,
            (Ok(Some("diff --git a/x b/x\n".to_owned())), 2)
        );
        assert_eq!(read("acme/app", 2).await, (Ok(None), 1));
    }

    #[tokio::test]
    async fn since_a_commit_drops_what_the_base_brought_and_keeps_what_was_undone() {
        assert_eq!(
            read_since("acme/app", 4, Some("a1")).await,
            (
                Ok(Some(
                    "diff --git a/x b/x\n@@ -1 +1 @@\n+two\n\
                     diff --git \"a/\\303\\251\" \"b/\\303\\251\"\n@@ -0,0 +1 @@\n+accent\n\
                     diff --git a/gone b/gone\n@@ -1 +1 @@\n-fix\n"
                        .to_owned()
                )),
                5
            )
        );
        assert_eq!(
            read_since("acme/app", 4, Some("a1/../x")).await,
            (
                Err("GitHub request failed: not a commit: a1/../x".to_owned()),
                2
            )
        );
    }

    #[tokio::test]
    async fn after_a_rewrite_approved_lines_are_hidden_and_dropped_ones_shown() {
        assert_eq!(
            read_since("acme/app", 5, Some("a1")).await,
            (
                Ok(Some(
                    "diff --git a/x b/x\n@@ -1,2 +1,3 @@\n keep\n one\n+three\n\
                     diff --git a/gone b/gone\n@@ -1,1 +1,0 @@\n-fix\n"
                        .to_owned()
                )),
                5
            )
        );
    }

    #[tokio::test]
    async fn the_same_commits_are_compared_once() {
        let stub = Stub::start(pulls).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = GhClient::connect(config, gate).await.unwrap();
        let cache = DiffCache::default();
        let mut read = Vec::new();

        for _ in 0..2 {
            let found = open_pr_diff(&client, &cache, "acme/app", 4, Some("a1")).await;
            read.push((found.unwrap(), stub.requests().len()));
        }

        assert_eq!(read[1].0, read[0].0);
        assert_eq!((read[0].1, read[1].1), (5, 6));
    }

    #[tokio::test]
    async fn a_diff_is_held_by_its_head_commit_until_read_fresh() {
        let stub = Stub::start(pulls).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = GhClient::connect(config, gate).await.unwrap();
        let cache = DiffCache::default();
        let mut requests = Vec::new();

        for fresh in [false, false, true] {
            pr_diff(&client, &cache, "acme/app", 4, fresh)
                .await
                .unwrap();
            requests.push(stub.requests().len());
        }

        assert_eq!(requests, [2, 3, 5]);
    }

    #[tokio::test]
    async fn a_closed_pr_still_has_a_diff_to_read() {
        let stub = Stub::start(pulls).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = GhClient::connect(config, gate).await.unwrap();

        let read = pr_diff(&client, &DiffCache::default(), "acme/app", 2, false).await;

        assert_eq!(
            read.map_err(|error| error.to_string()),
            Err("GitHub returned HTTP 406: too large".to_owned())
        );
        assert_eq!(stub.requests().len(), 2);
    }

    #[tokio::test]
    async fn a_refused_diff_and_a_bad_repo_name_are_errors() {
        assert_eq!(
            read("acme/app", 3).await,
            (Err("GitHub returned HTTP 406: too large".to_owned()), 2)
        );
        assert_eq!(
            read("acme/..", 1).await,
            (
                Err("GitHub request failed: not a repository: acme/..".to_owned()),
                0
            )
        );
    }
}
