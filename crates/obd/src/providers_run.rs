//! `GET /view/providers/<ws>/<repo>`: the providers of one worktree, read on each request.

use std::path::Path;

use ob_detect::{Report, gather, report};
use ob_env::Env;
use ob_git::worktree::Cli as GitCli;
use ob_ids::{RepoName, WorkspaceName};
use serde_json::json;

use crate::handler::Reply;
use crate::providers::PROVIDERS;

pub(crate) const PREFIX: &str = "/view/providers/";

/// The workspace and repo a path names; none for one that is not this view's.
pub(crate) fn providers_of(path: &str) -> Option<(WorkspaceName, RepoName)> {
    let (ws, repo) = path.strip_prefix(PREFIX)?.split_once('/')?;

    Some((ws.parse().ok()?, repo.parse().ok()?))
}

fn read(root: &Path, dir: &Path) -> Result<Report, String> {
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
        vocabulary: PROVIDERS.vocabulary(),
    };
    let text = dir.to_str().ok_or_else(|| "not a UTF-8 path".to_owned())?;
    let read = ob_config_run::provider_config(&env, &GitCli, Some(text))?;

    Ok(report(
        PROVIDERS,
        &gather(PROVIDERS, &read.dir),
        &read.config,
        &read.overrides,
    ))
}

pub(crate) fn answer(root: &Path, ws: &WorkspaceName, repo: &RepoName) -> Reply {
    let dir = root.join(ws.to_string()).join(repo.to_string());

    if !dir.is_dir() {
        return Reply::json(404, &json!({ "error": "not found" }));
    }

    match read(root, &dir) {
        Ok(found) => Reply::json(200, &json!(found)),
        Err(why) => Reply::json(500, &json!({ "error": why })),
    }
}
