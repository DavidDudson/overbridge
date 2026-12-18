//! Stopping what a workspace's repos run before they go (`stopApps` of `src/remove.ts` and `closeBrowsers` of `src/apps.ts`).

use std::path::Path;

use ob_apps::{
    Found, Status, System, kill_group, read_record, record_path, specs_of, status_of, stop_app,
};
use ob_ws::repo_config;

use crate::rm_types::{RemoveError, failed, tree};

/// The record id of a repo's browser panel; no app id starts with `@`.
const BROWSER_RECORD_ID: &str = "@browser";

/// Every app of the workspace's repos that has a spec. A repo whose config cannot be read lists none, as the panel does (it shows the
/// problem and no apps).
fn apps_of(root: &Path, ws: &str, repos: &[String]) -> Vec<Found> {
    repos
        .iter()
        .flat_map(|repo| {
            let dir = tree(root, ws, repo);
            let specs = repo_config(root, &dir, repo)
                .ok()
                .and_then(|config| specs_of(&config))
                .unwrap_or_default();

            specs.into_iter().map(move |spec| Found {
                repo: repo.clone(),
                dir: dir.clone(),
                spec,
            })
        })
        .collect()
}

/// End the browser panel of every repo of `ws`, from its record alone: the workspace's own folder may be gone already.
pub(crate) fn close_browsers(root: &Path, ws: &str) -> Vec<String> {
    let host = System;
    let Ok(repos) = std::fs::read_dir(root.join(ws).join(".overbridge").join("apps")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = repos
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();

    names
        .into_iter()
        .filter(|repo| {
            let Some(record) = read_record(root, ws, repo, BROWSER_RECORD_ID) else {
                return false;
            };

            kill_group(&host, record.pid);
            drop(std::fs::remove_file(record_path(
                root,
                ws,
                repo,
                BROWSER_RECORD_ID,
            )));

            true
        })
        .collect()
}

/// Stop every app of `ws` (its repos `repos`, under the workspaces root `root`) that is running or starting, then its browser panels.
///
/// # Errors
/// [`RemoveError::Failed`] when an app's own `stop` command failed.
pub fn stop_apps(root: &Path, ws: &str, repos: &[String]) -> Result<(), RemoveError> {
    let host = System;

    for app in apps_of(root, ws, repos) {
        if matches!(
            status_of(root, &host, ws, &app),
            Status::Running | Status::Starting
        ) {
            stop_app(&host, root, ws, &app).map_err(|fault| failed(fault.to_string()))?;
        }
    }
    close_browsers(root, ws);

    Ok(())
}
