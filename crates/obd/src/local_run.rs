//! `GET /view/local/<ws>`: what of a workspace exists only on this machine, read on demand.

use std::path::PathBuf;

use ob_proto::gui::LocalWork;
use ob_ws::{SystemLocalGit, local_claims, local_work, snapshots};
use serde_json::json;

use crate::gh_run::GhHandle;
use crate::handler::Reply;
use crate::watch_stacks::repo_slugs;

const PREFIX: &str = "/view/local/";

/// The workspace a `GET /view/local/<ws>` path names.
#[must_use]
pub fn local_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.starts_with('.') && !name.contains('/'))
}

fn read(root: &std::path::Path, ws: &str) -> Result<LocalWork, Reply> {
    local_claims(&crate::files::meta_dir(root), ws).map_or_else(
        || {
            Err(Reply::json(
                404,
                &json!({ "error": format!("no workspace {ws}") }),
            ))
        },
        |claims| {
            let repos = snapshots(&SystemLocalGit, &root.join(ws), &claims);

            Ok(local_work(ws, repos))
        },
    )
}

async fn count_comments(root: &std::path::Path, work: &mut LocalWork, gh: &GhHandle) {
    let Ok(slugs) = repo_slugs(root) else {
        return;
    };
    for repo in &mut work.repos {
        if let Some((Some(slug), number)) = slugs.get(&repo.repo).zip(repo.safe.pr) {
            repo.safe.review_comments = gh.review_comments(slug.clone(), number).await;
        }
    }
}

/// Answers one `GET /view/local/<ws>` over the workspaces in `root`.
pub async fn answer(root: PathBuf, ws: &str, gh: Option<&GhHandle>) -> Reply {
    let (name, dir) = (ws.to_owned(), root.clone());
    let aborted = || Reply::json(500, &json!({ "error": "local work read aborted" }));
    let mut work = match tokio::task::spawn_blocking(move || read(&dir, &name)).await {
        Ok(Ok(work)) => work,
        Ok(Err(refused)) => return refused,
        Err(_) => return aborted(),
    };
    if let Some(gh) = gh {
        count_comments(&root, &mut work, gh).await;
    }

    serde_json::to_value(work).map_or_else(
        |error| Reply::json(500, &json!({ "error": error.to_string() })),
        |view| Reply::json(200, &view),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use ob_gh::{GhBulk, GhBulkPolicy, GhError, GraphQl, RateGate, system_clock};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::Value;

    use super::*;
    use crate::gh_run::{Links, Settings};

    #[rstest]
    #[case("/view/local/w1", Some("w1"))]
    #[case("/view/local/", None)]
    #[case("/view/local/..", None)]
    #[case("/view/local/a/b", None)]
    fn a_workspace_is_named_by_one_segment(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(local_of(path), want);
    }

    struct Recorded(Value);

    impl GraphQl for Recorded {
        fn query(
            &self,
            _: &str,
            _: &Value,
            _: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            std::future::ready(Ok(self.0.clone()))
        }
    }

    fn gh(root: &std::path::Path) -> GhHandle {
        let reply = json!({ "data": { "repository": { "i7": {
            "number": 7,
            "headRefName": "feat/x",
            "state": "OPEN",
            "reviewThreads": {
                "pageInfo": { "hasNextPage": false },
                "nodes": [
                    { "isResolved": true, "comments": { "totalCount": 3 } },
                    { "isResolved": false, "comments": { "totalCount": 2 } },
                ],
            },
        } } } });
        let bulk = move || {
            GhBulk::new(
                Recorded(reply.clone()),
                Arc::new(RateGate::new(system_clock())),
                system_clock(),
                GhBulkPolicy::default(),
                Duration::ZERO,
            )
        };
        GhHandle::new(
            bulk(),
            bulk,
            Settings::from_json(&json!({})),
            Links {
                root: root.to_path_buf(),
                upstream: None,
                also: Arc::new(|_, _| 0),
            },
        )
    }

    #[tokio::test]
    async fn a_claimed_pull_request_carries_its_review_comment_count() {
        let root = tempfile::tempdir().unwrap();
        let meta = crate::files::meta_dir(root.path());
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::create_dir_all(root.path().join("w1/app")).unwrap();
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"w1":{"repos":{"app":{"pr":7}}}}}"#,
        )
        .unwrap();
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.app]\nurl = \"git@github.com:acme/app.git\"\n",
        )
        .unwrap();

        let got = answer(root.path().to_path_buf(), "w1", Some(&gh(root.path()))).await;

        let view: Value = serde_json::from_str(&got.body).unwrap();
        assert_eq!(
            view.pointer("/repos/0/safe/reviewComments"),
            Some(&json!(5))
        );
    }

    #[rstest]
    #[case("w1", 200)]
    #[case("w2", 404)]
    #[tokio::test]
    async fn only_a_listed_workspace_has_a_view(#[case] ws: &str, #[case] status: u16) {
        let root = tempfile::tempdir().unwrap();
        let meta = crate::files::meta_dir(root.path());
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"w1":{"repos":{}}}}"#,
        )
        .unwrap();

        assert_eq!(
            answer(root.path().to_path_buf(), ws, None).await.status,
            status
        );
    }
}
