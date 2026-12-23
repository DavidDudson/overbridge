//! `GET /view/local/<ws>`: what of a workspace exists only on this machine, read on demand.

use std::path::PathBuf;

use ob_ws::{SystemLocalGit, local_claims, local_work, snapshots};
use serde_json::json;

use crate::handler::Reply;

/// The prefix of the route.
const PREFIX: &str = "/view/local/";

/// The workspace a `GET /view/local/<ws>` path names.
#[must_use]
pub fn local_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.starts_with('.') && !name.contains('/'))
}

fn view(root: &std::path::Path, ws: &str) -> Reply {
    local_claims(&crate::files::meta_dir(root), ws).map_or_else(
        || Reply::json(404, &json!({ "error": format!("no workspace {ws}") })),
        |claims| {
            let repos = snapshots(&SystemLocalGit, &root.join(ws), &claims);

            serde_json::to_value(local_work(ws, repos)).map_or_else(
                |error| Reply::json(500, &json!({ "error": error.to_string() })),
                |view| Reply::json(200, &view),
            )
        },
    )
}

/// Answers one `GET /view/local/<ws>` over the workspaces in `root`.
pub async fn answer(root: PathBuf, ws: &str) -> Reply {
    let name = ws.to_owned();

    tokio::task::spawn_blocking(move || view(&root, &name))
        .await
        .unwrap_or_else(|_| Reply::json(500, &json!({ "error": "local work read aborted" })))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/view/local/w1", Some("w1"))]
    #[case("/view/local/", None)]
    #[case("/view/local/..", None)]
    #[case("/view/local/a/b", None)]
    fn a_workspace_is_named_by_one_segment(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(local_of(path), want);
    }

    #[rstest]
    #[case("w1", 200)]
    #[case("w2", 404)]
    fn only_a_listed_workspace_has_a_view(#[case] ws: &str, #[case] status: u16) {
        let root = tempfile::tempdir().unwrap();
        let meta = crate::files::meta_dir(root.path());
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"w1":{"repos":{}}}}"#,
        )
        .unwrap();

        assert_eq!(view(root.path(), ws).status, status);
    }
}
