//! `GET /view/local/<ws>`: what of a workspace exists only on this machine, read on demand.

use std::path::PathBuf;

use ob_proto::gui::LocalWork;
use ob_ws::{SystemLocalGit, local_work, read_local_claims, snapshots};
use serde_json::json;
use tokio::task::JoinSet;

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

type Claimed = Vec<(usize, String, u64)>;

fn read(root: &std::path::Path, ws: &str) -> Result<LocalWork, Reply> {
    let claims = read_local_claims(&crate::files::meta_dir(root), ws)
        .map_err(|fault| Reply::json(500, &json!({ "error": fault.to_string() })))?
        .ok_or_else(|| Reply::json(404, &json!({ "error": format!("no workspace {ws}") })))?;
    let repos = snapshots(&SystemLocalGit, &root.join(ws), &claims);

    Ok(local_work(ws, repos))
}

fn claimed(root: &std::path::Path, work: &LocalWork) -> Claimed {
    let Ok(slugs) = repo_slugs(root) else {
        return Claimed::new();
    };
    work.repos
        .iter()
        .enumerate()
        .filter_map(|(at, repo)| {
            let slug = slugs.get(&repo.repo)?.clone()?;
            Some((at, slug, repo.safe.pr?))
        })
        .collect()
}

async fn count_comments(work: &mut LocalWork, claimed: Claimed, gh: &GhHandle) {
    let mut reads = JoinSet::new();
    for (at, slug, number) in claimed {
        let gh = gh.clone();
        reads.spawn(async move { (at, gh.review_comments(slug, number).await) });
    }
    while let Some(read) = reads.join_next().await {
        if let Ok((at, count)) = read
            && let Some(repo) = work.repos.get_mut(at)
        {
            repo.safe.review_comments = count;
        }
    }
}

/// Answers one `GET /view/local/<ws>` over the workspaces in `root`.
pub async fn answer(root: PathBuf, ws: &str, gh: Option<&GhHandle>) -> Reply {
    let name = ws.to_owned();
    let read = crate::meter::blocking("view", format!("local/{ws}"), move || {
        let work = read(&root, &name)?;
        let claimed = claimed(&root, &work);
        Ok::<_, Reply>((work, claimed))
    });
    let (mut work, claimed) = match read.await {
        Ok(Ok(read)) => read,
        Ok(Err(refused)) => return refused,
        Err(_) => {
            return Reply::json(500, &json!({ "error": "local work read aborted" }));
        }
    };
    if let Some(gh) = gh {
        count_comments(&mut work, claimed, gh).await;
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

    use ob_ghcli::{RateGate, system_clock};
    use ob_provider_github_run::{GhBulk, GhBulkPolicy, GhError, GraphQl};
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
