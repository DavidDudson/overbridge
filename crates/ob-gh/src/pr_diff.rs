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
) -> Result<Option<String>, GhError> {
    if !is_slug(repo) {
        return Err(GhError::Transport(format!("not a repository: {repo}")));
    }
    let path = format!("/repos/{repo}/pulls/{number}");
    let pull = ok(client.rest_get(&path, &[], false).await?)?;
    let state = serde_json::from_str::<Value>(&pull)
        .ok()
        .and_then(|pull| pull.get("state")?.as_str().map(str::to_owned));
    if state.as_deref() != Some("open") {
        return Ok(None);
    }
    ok(client.rest_get(&path, &[("accept", DIFF)], false).await?).map(Some)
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
            ("/repos/acme/app/pulls/2", false) => Reply::json(200, r#"{"state":"closed"}"#),
            _ => Reply::json(406, "too large"),
        }
    }

    async fn read(repo: &str, number: u64) -> (Result<Option<String>, String>, usize) {
        let stub = Stub::start(pulls).await;
        let config = ClientConfig {
            api_base: stub.url(),
            token: Token::Fixed("tok".into()),
            ..ClientConfig::default()
        };
        let gate = Arc::new(RateGate::new(system_clock()));
        let client = GhClient::connect(config, gate).await.unwrap();
        let found = open_pr_diff(&client, repo, number).await;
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
