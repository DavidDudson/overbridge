use std::collections::HashSet;

use serde_json::Value;

use crate::client::{GhClient, GhError, RestReply};

const DIFF: &str = "application/vnd.github.diff";

fn is_slug(repo: &str) -> bool {
    let part = |text: &str| {
        !text.is_empty()
            && text != "."
            && text != ".."
            && text
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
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
    repo: &str,
    number: u64,
    since: Option<&str>,
) -> Result<Option<String>, GhError> {
    if !is_slug(repo) {
        return Err(GhError::Transport(format!("not a repository: {repo}")));
    }
    let path = format!("/repos/{repo}/pulls/{number}");
    let pull = ok(client.rest_get(&path, &[], false).await?)?;
    let pull = serde_json::from_str::<Value>(&pull).unwrap_or_default();
    if pull.get("state").and_then(Value::as_str) != Some("open") {
        return Ok(None);
    }
    let whole = ok(client.rest_get(&path, &[("accept", DIFF)], false).await?)?;
    let Some(since) = since else {
        return Ok(Some(whole));
    };
    let head = pull
        .pointer("/head/sha")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !is_commit(since) || !is_commit(head) {
        return Err(GhError::Transport(format!("not a commit: {since}")));
    }
    let path = format!("/repos/{repo}/compare/{since}...{head}");
    let new = ok(client.rest_get(&path, &[("accept", DIFF)], false).await?)?;
    Ok(Some(of_the_pr(&new, &whole)))
}

fn is_commit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn path_of(header: &str) -> Option<&str> {
    header
        .strip_prefix("diff --git ")?
        .rsplit_once(" b/")
        .map(|(_, path)| path.trim_end())
}

fn of_the_pr(new: &str, whole: &str) -> String {
    let files: HashSet<&str> = whole.lines().filter_map(path_of).collect();
    let mut keep = false;
    new.split_inclusive('\n')
        .filter(|line| {
            if let Some(path) = path_of(line) {
                keep = files.contains(path);
            }
            keep
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::client::{ClientConfig, Token};
    use crate::rate::{RateGate, system_clock};
    use crate::testkit::{Reply, Request, Stub};

    fn pulls(request: &Request) -> Reply {
        let diff = request.header("accept") == Some(DIFF);
        match (request.path.as_str(), diff) {
            ("/repos/acme/app/pulls/1" | "/repos/acme/app/pulls/3", false) => {
                Reply::json(200, r#"{"state":"open"}"#)
            }
            ("/repos/acme/app/pulls/1", true) => Reply::json(200, "diff --git a/x b/x\n"),
            ("/repos/acme/app/pulls/4", false) => {
                Reply::json(200, r#"{"state":"open","head":{"sha":"b2"}}"#)
            }
            ("/repos/acme/app/pulls/4", true) => Reply::json(200, "diff --git a/x b/x\n+one\n"),
            ("/repos/acme/app/compare/a1...b2", true) => Reply::json(
                200,
                "diff --git a/base b/base\n+merged\ndiff --git a/x b/x\n+two\n",
            ),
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
        let found = open_pr_diff(&client, repo, number, since).await;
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
    async fn since_a_commit_keeps_only_the_new_changes_to_the_prs_files() {
        assert_eq!(
            read_since("acme/app", 4, Some("a1")).await,
            (Ok(Some("diff --git a/x b/x\n+two\n".to_owned())), 3)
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
