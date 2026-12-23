//! `GET /view/diff/<ws>`: the diff of a workspace's repo folders, read in obd for every frontend.
//!
//! The pure parts (the diff host and the hunk patch) are in `ob-action`. A hunk is applied by the `diff-patch` action, a command the
//! daemon runs; this module reads and watches. A workspace with held review findings is shown its branch diff with them. A workspace a frontend has read is looked at every `POLL`, and one `diff:<ws>` event
//! tells the frontends when it moved, whoever moved it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ob_action::{DiffHost, Failure, HeldMark, SystemGit, Tier};
use ob_findings::held::{Read, Severity, read_held};
use serde_json::{Value, json};

use crate::files::meta_dir;
use crate::handler::Reply;

/// The prefix of the route.
const PREFIX: &str = "/view/diff/";

/// How long one `git` read may take.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// How often a watched workspace's diff is read again.
const POLL: Duration = Duration::from_secs(2);

/// How long after its last read a workspace's diff stays watched.
const WATCH_TTL: Duration = Duration::from_secs(300);

/// The workspace a `GET /view/diff/<ws>` path names.
#[must_use]
pub fn diff_of(path: &str) -> Option<&str> {
    path.strip_prefix(PREFIX)
        .filter(|name| !name.is_empty() && !name.contains('/'))
}

/// The event key of a workspace's diff.
#[must_use]
pub fn diff_key(ws: &str) -> String {
    format!("diff:{ws}")
}

/// The findings held for `ws`, as the diff view carries them.
fn held_marks(meta: &Path, ws: &str) -> Vec<HeldMark> {
    let Read::Held(held) = read_held(meta, ws) else {
        return Vec::new();
    };
    held.findings
        .into_iter()
        .map(|found| HeldMark {
            file: found.file,
            line: usize::try_from(found.line).unwrap_or_default(),
            severity: match found.severity {
                Severity::ChangeRequested => Tier::ChangeRequested,
                Severity::Nit => Tier::Nit,
                Severity::Future => Tier::Future,
            },
            keep: found.keep,
            summary: found.summary,
        })
        .collect()
}

/// The diff host over the workspaces root.
#[derive(Clone)]
pub struct DiffHandle {
    host: Arc<DiffHost<SystemGit>>,
}

impl std::fmt::Debug for DiffHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("DiffHandle").finish_non_exhaustive()
    }
}

impl DiffHandle {
    /// A host over the workspaces in `root`.
    #[must_use]
    pub fn new(root: std::path::PathBuf) -> Self {
        let meta = meta_dir(&root);
        let host = DiffHost::new(root, SystemGit::new(GIT_LIMIT), 0)
            .with_held(move |ws| held_marks(&meta, ws));
        Self {
            host: Arc::new(host),
        }
    }

    fn view(&self, ws: &str, scope: Scope) -> Result<Value, Failure> {
        let view = match scope {
            Scope::Tree => self.host.view(ws, Instant::now())?,
            Scope::Branch => self.host.branch_view(ws)?,
        };
        serde_json::to_value(view).map_err(|error| Failure::new(error.to_string()))
    }

    fn changed(&self) -> Vec<String> {
        self.host.changed(Instant::now(), WATCH_TTL)
    }
}

/// What a read of a diff compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The working tree against `HEAD`, watched for changes.
    Tree,
    /// The commits of the branch against its merge base with the default branch (`?scope=branch`).
    Branch,
}

/// The scope a query names: `scope=branch` is the branch, anything else the working tree.
#[must_use]
pub fn scope_of(query: Option<&str>) -> Scope {
    let branch = query.is_some_and(|text| text.split('&').any(|pair| pair == "scope=branch"));

    if branch { Scope::Branch } else { Scope::Tree }
}

/// Answers one `GET /view/diff/<ws>`.
pub async fn answer(handle: &DiffHandle, ws: &str, scope: Scope) -> Reply {
    let (worker, name) = (handle.clone(), ws.to_owned());
    match tokio::task::spawn_blocking(move || worker.view(&name, scope)).await {
        Ok(Ok(view)) => Reply::json(200, &view),
        Ok(Err(error)) => Reply::json(404, &json!({ "error": error.to_string() })),
        Err(_) => Reply::json(500, &json!({ "error": "diff read aborted" })),
    }
}

/// Looks at the watched diffs every `POLL` and hands the key of each workspace that moved to `publish`. Never returns.
pub async fn watch(handle: DiffHandle, publish: impl Fn(&str) + Send + Sync + 'static) {
    let mut tick = tokio::time::interval(POLL);
    loop {
        tick.tick().await;
        let worker = handle.clone();
        let Ok(moved) = tokio::task::spawn_blocking(move || worker.changed()).await else {
            continue;
        };
        for ws in moved {
            publish(&diff_key(&ws));
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("/view/diff/w1", Some("w1"))]
    #[case("/view/diff/", None)]
    #[case("/view/diff/a/b", None)]
    #[case("/view/top/w1", None)]
    fn the_route_names_one_workspace(#[case] path: &str, #[case] want: Option<&str>) {
        assert_eq!(diff_of(path), want);
    }

    #[rstest]
    #[case(None, Scope::Tree)]
    #[case(Some("scope=branch"), Scope::Branch)]
    #[case(Some("x=1&scope=branch"), Scope::Branch)]
    #[case(Some("scope=tree"), Scope::Tree)]
    fn the_query_picks_the_scope(#[case] query: Option<&str>, #[case] want: Scope) {
        assert_eq!(scope_of(query), want);
    }
}
