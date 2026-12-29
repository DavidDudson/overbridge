//! How a language server follows its workspace: which folder a path belongs to, whether that workspace may be served, and
//! where a server's build folder lives.
//!
//! The rules are pure over a parsed `state.json`, so the daemon decides the same way for a query, a sweep and a cleanup. They
//! fail closed: a workspace the state does not list, cannot be read, or marks as removing, iceboxed, admin or review is
//! never served, and a build folder is only deleted for a workspace the state proves is gone.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use ob_lsp::policy::Key;
use ob_proto::state::State;
use ob_sweep::is_orchestration_tab;

/// Where a path sits in the overbridge root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// The workspace folder's name.
    pub ws: String,
    /// The worktree folder's path: `<root>/<ws>/<repo>`.
    pub worktree: PathBuf,
}

/// The workspace and worktree that `path` is inside, or none for a path outside every worktree of `root`.
#[must_use]
pub fn locate(root: &Path, path: &Path) -> Option<Located> {
    let rest = path.strip_prefix(root).ok()?;
    let mut parts = rest.components();
    let (Some(Component::Normal(ws)), Some(Component::Normal(repo))) = (parts.next(), parts.next())
    else {
        return None;
    };
    let ws = ws.to_str().filter(|name| plain_segment(name))?;
    repo.to_str().filter(|name| plain_segment(name))?;
    if parts.any(|part| matches!(part, Component::ParentDir)) {
        return None;
    }

    Some(Located {
        ws: ws.to_owned(),
        worktree: root.join(ws).join(repo),
    })
}

/// A folder name that cannot leave its place: no separators, no leading dot.
#[must_use]
pub fn plain_segment(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|item| item.is_ascii_alphanumeric() || matches!(item, '-' | '_' | '.'))
}

/// Why a workspace is not served, or none when it is. `items_of(armada)` is its items, true for a stalled one; it only
/// words the refusal of a held workspace.
#[must_use]
pub fn refusal(
    ws: &str,
    state: Option<&State>,
    items_of: &dyn Fn(&str) -> Option<BTreeMap<String, bool>>,
) -> Option<&'static str> {
    let Some(state) = state else {
        return Some("workspace state is unreadable");
    };
    let Some(item) = state.workspaces.get(ws) else {
        return Some("not a registered workspace");
    };
    if is_orchestration_tab(ws) {
        Some("an orchestration tab has no language server")
    } else if item.admin.is_some() {
        Some("an admin workspace has no language server")
    } else if item.review.is_some() {
        Some("a review workspace has no language server")
    } else if item.removing.is_some() {
        Some("the workspace is being removed")
    } else if item.iceboxed.is_some() {
        Some(match item.held_phrase(items_of) {
            "paused" => "the workspace is paused",
            "in local review" => "the workspace is in local review",
            _ => "the workspace is iceboxed",
        })
    } else if item.lsp.is_none() {
        Some(NOT_OPTED_IN)
    } else {
        None
    }
}

/// What a refused call says to a workspace that never opted in.
pub const NOT_OPTED_IN: &str = "language servers are off for this workspace. Run `overbridge lsp enable` to opt in (nothing was started)";

/// The marker files to write and to delete so `<meta>/lsp-optin` lists exactly the workspaces that may be served.
#[must_use]
pub fn marker_plan(state: &State, existing: &[String]) -> (Vec<String>, Vec<String>) {
    let served: Vec<String> = state
        .workspaces
        .keys()
        .filter(|ws| plain_segment(ws) && refusal(ws, Some(state), &|_| None).is_none())
        .cloned()
        .collect();
    let add = served
        .iter()
        .filter(|ws| !existing.contains(ws))
        .cloned()
        .collect();
    let remove = existing
        .iter()
        .filter(|ws| !served.contains(ws))
        .cloned()
        .collect();

    (add, remove)
}

/// Whether the server of `key` must stop.
///
/// Its path is in no workspace, or the workspace is not served (removed, iceboxed, admin, review,
/// or not opted in). An unreadable state serves nothing, so it also stops nothing here: the caller
/// skips this check then.
#[must_use]
pub fn is_unserved(root: &Path, key: &Key, state: Option<&State>) -> bool {
    locate(root, &key.root).is_none_or(|found| refusal(&found.ws, state, &|_| None).is_some())
}

/// Whether the state proves the workspace is gone or going, so its build folder may be deleted. An unreadable state proves
/// nothing.
#[must_use]
pub fn is_gone(ws: &str, state: Option<&State>) -> bool {
    state.is_some_and(|state| {
        state
            .workspaces
            .get(ws)
            .is_none_or(|item| item.removing.is_some())
    })
}

/// The project root for a file, found by walking up from it.
///
/// It is the folder under `worktree` holding one of `markers`: the nearest one, or the outermost when `outermost` is set (a
/// Cargo workspace root rather than a member crate).
#[must_use]
pub fn project_root(
    worktree: &Path,
    file: &Path,
    markers: &[String],
    outermost: bool,
    has_marker: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let mut found = None;
    let mut folder = file.parent();

    while let Some(current) = folder.filter(|item| item.starts_with(worktree)) {
        if markers
            .iter()
            .any(|marker| has_marker(&current.join(marker)))
        {
            if !outermost {
                return Some(current.to_path_buf());
            }
            found = Some(current.to_path_buf());
        }
        folder = current.parent();
    }

    found
}

/// The build folder of a workspace: one for all its servers, deleted with the workspace.
#[must_use]
pub fn target_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("lsp").join(ws).join("target")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn state(text: &str) -> State {
        serde_json::from_str(text).unwrap()
    }

    fn world() -> State {
        state(
            r#"{"version":1,"workspaces":{
                "live":{"repos":{},"lsp":{"since":"x"}}, "plain":{"repos":{}},
                "ice":{"repos":{},"lsp":{"since":"x"},"iceboxed":{"since":"x"}},
                "gone":{"repos":{},"lsp":{"since":"x"},"removing":{"since":"x"}},
                "ad":{"repos":{},"lsp":{"since":"x"},"admin":{"since":"x"}},
                "rev":{"repos":{},"lsp":{"since":"x"},"review":{"slug":"o/n","pr":1,"status":"ready","since":"x"}},
                "@perf":{"repos":{},"lsp":{"since":"x"}}}}"#,
        )
    }

    #[rstest]
    #[case::inside("/r/live/repo/src/a.rs", Some(("live", "/r/live/repo")))]
    #[case::at_the_worktree("/r/live/repo", Some(("live", "/r/live/repo")))]
    #[case::too_shallow("/r/live", None)]
    #[case::outside("/elsewhere/live/repo/a.rs", None)]
    #[case::dotted_workspace("/r/.overbridge/repo/a.rs", None)]
    #[case::dotdot("/r/live/repo/../x/a.rs", None)]
    fn paths_are_located_by_prefix_only(#[case] path: &str, #[case] want: Option<(&str, &str)>) {
        let want = want.map(|(ws, tree)| Located {
            ws: ws.into(),
            worktree: PathBuf::from(tree),
        });

        assert_eq!(locate(Path::new("/r"), Path::new(path)), want);
    }

    #[rstest]
    #[case::live("live", None)]
    #[case::never_opted_in("plain", Some(NOT_OPTED_IN))]
    #[case::iceboxed("ice", Some("the workspace is iceboxed"))]
    #[case::removing("gone", Some("the workspace is being removed"))]
    #[case::admin("ad", Some("an admin workspace has no language server"))]
    #[case::review("rev", Some("a review workspace has no language server"))]
    #[case::orchestration("@perf", Some("an orchestration tab has no language server"))]
    #[case::unknown("nobody", Some("not a registered workspace"))]
    fn only_a_live_workspace_is_served(#[case] ws: &str, #[case] want: Option<&str>) {
        assert_eq!(refusal(ws, Some(&world()), &|_| None), want);
    }

    #[rstest]
    #[case::adds_the_served_only(&[], &["live"], &[])]
    #[case::keeps_a_right_one(&["live"], &[], &[])]
    #[case::removes_every_stale_one(&["live", "plain", "ice", "gone", "ghost"], &[], &["plain", "ice", "gone", "ghost"])]
    fn markers_follow_the_workspaces_that_may_be_served(
        #[case] existing: &[&str],
        #[case] add: &[&str],
        #[case] remove: &[&str],
    ) {
        let existing: Vec<String> = existing.iter().map(|ws| (*ws).to_owned()).collect();

        assert_eq!(
            marker_plan(&world(), &existing),
            (
                add.iter().map(|ws| (*ws).to_owned()).collect::<Vec<_>>(),
                remove.iter().map(|ws| (*ws).to_owned()).collect::<Vec<_>>()
            )
        );
    }

    #[test]
    fn a_workspace_on_a_stalled_armada_item_is_refused_as_iceboxed() {
        let state: State =
            serde_json::from_value(serde_json::json!({"version": 1, "workspaces": {"w": {
                "created": "x", "repos": {},
                "iceboxed": {"since": "x", "reason": "blocked",
                    "blocked": {"armada": "night", "onItem": "app#7"}},
            }}}))
            .expect("state");
        let stalled = |_: &str| Some(BTreeMap::from([("app#7".to_owned(), true)]));

        assert_eq!(
            refusal("w", Some(&state), &stalled),
            Some("the workspace is iceboxed")
        );
    }

    #[test]
    fn an_unreadable_state_serves_nothing_and_deletes_nothing() {
        assert_eq!(
            refusal("live", None, &|_| None),
            Some("workspace state is unreadable")
        );
        assert!(!is_gone("live", None));
    }

    #[rstest]
    #[case("live", false)]
    #[case("ice", false)]
    #[case("gone", true)]
    #[case("nobody", true)]
    fn a_build_folder_is_deleted_only_for_a_workspace_that_is_gone(
        #[case] ws: &str,
        #[case] want: bool,
    ) {
        assert_eq!(is_gone(ws, Some(&world())), want);
    }

    #[rstest]
    #[case::nearest(false, "/w/r/crates/a")]
    #[case::outermost(true, "/w/r")]
    fn the_root_is_a_marker_folder_under_the_worktree(#[case] outermost: bool, #[case] want: &str) {
        let markers = vec!["Cargo.toml".to_owned()];
        let has = |path: &Path| {
            matches!(
                path.to_str(),
                Some("/w/r/Cargo.toml" | "/w/r/crates/a/Cargo.toml" | "/w/Cargo.toml")
            )
        };

        let got = project_root(
            Path::new("/w/r"),
            Path::new("/w/r/crates/a/src/lib.rs"),
            &markers,
            outermost,
            has,
        );

        assert_eq!(got, Some(PathBuf::from(want)));
    }

    #[test]
    fn no_marker_below_the_worktree_means_no_root() {
        let markers = vec!["Cargo.toml".to_owned()];

        assert_eq!(
            project_root(
                Path::new("/w/r"),
                Path::new("/w/r/a.rs"),
                &markers,
                true,
                |_| false
            ),
            None
        );
    }

    #[test]
    fn the_build_folder_is_per_workspace() {
        assert_eq!(
            target_dir(Path::new("/m"), "ws1"),
            PathBuf::from("/m/lsp/ws1/target")
        );
    }
}
