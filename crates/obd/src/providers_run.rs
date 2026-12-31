//! `GET /view/providers/<ws>/<repo>`: the providers of one worktree. What the worktree shows is kept until its
//! `HEAD` moves; config is read every time, so an override shows at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ob_cli::{Env, GitCli};
use ob_detect::{Found, Report, gather, head, report};
use ob_ids::{RepoName, WorkspaceName};
use serde_json::json;

use crate::handler::Reply;
use crate::providers::PROVIDERS;

pub(crate) const PREFIX: &str = "/view/providers/";

/// Detection by worktree, with the `HEAD` it was read at.
#[derive(Debug, Default)]
pub(crate) struct Detected(Mutex<HashMap<PathBuf, (String, Found)>>);

impl Detected {
    fn of(&self, dir: &Path) -> Found {
        let Some(at) = head(dir) else {
            return gather(PROVIDERS, dir);
        };
        let held = || self.0.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some((_, found)) = held().get(dir).filter(|(kept, _)| *kept == at) {
            return found.clone();
        }

        // read outside the lock: git may be slow
        let found = gather(PROVIDERS, dir);
        held().insert(dir.to_path_buf(), (at, found.clone()));

        found
    }
}

/// The workspace and repo a path names; none for one that is not this view's.
pub(crate) fn providers_of(path: &str) -> Option<(WorkspaceName, RepoName)> {
    let (ws, repo) = path.strip_prefix(PREFIX)?.split_once('/')?;

    Some((ws.parse().ok()?, repo.parse().ok()?))
}

fn read(root: &Path, detected: &Detected, dir: &Path) -> Result<Report, String> {
    let env = Env {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        name: None,
    };
    let text = dir.to_str().ok_or_else(|| "not a UTF-8 path".to_owned())?;
    let read = ob_cli::provider_config(&env, &GitCli, Some(text))?;

    Ok(report(
        PROVIDERS,
        &detected.of(&read.dir),
        &read.config,
        &read.overrides,
    ))
}

pub(crate) fn answer(
    root: &Path,
    detected: &Detected,
    ws: &WorkspaceName,
    repo: &RepoName,
) -> Reply {
    let dir = root.join(ws.to_string()).join(repo.to_string());

    if !dir.is_dir() {
        return Reply::json(404, &json!({ "error": "not found" }));
    }

    match read(root, detected, &dir) {
        Ok(found) => Reply::json(200, &json!(found)),
        Err(why) => Reply::json(500, &json!({ "error": why })),
    }
}
