//! Refresh a workspace's top cache as soon as its PR lands, instead of at the sidebar's next 60 s poll.
//!
//! Three things say a PR changed state before the poll does: a fresh @prs list read that no longer holds an open PR of a
//! workspace (merged, closed), a `gh` write the hook reported for a workspace (`POST /gh/invalidate?ws=`), and a webhook
//! (which expires the list, so the next list read is the first case). Each one force-refreshes `top:<ws>`, which rewrites
//! `<meta>/top/<ws>.json` and publishes `top:<ws>`, so the sidebar and the GUI redraw on that event.
//! `watch.landed-refresh` (root config, default true) turns it off.

use std::path::Path;

use serde_json::Value;

use crate::files::meta_dir;
use crate::handler::Core;

/// A gh write for a workspace refreshes its top cache at most this often, so a burst of comments is one read.
pub(crate) const WRITE_GAP_MS: i64 = 5_000;

/// An open PR that is open no more: its repo (`owner/name`) and head branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Landed {
    pub repo: String,
    pub branch: String,
}

fn key_of(row: &Value) -> Option<(String, u64)> {
    let repo = row.get("repo")?.as_str()?.to_lowercase();
    Some((repo, row.get("number")?.as_u64()?))
}

fn is_open(row: &Value) -> bool {
    row.get("merged") != Some(&Value::Bool(true))
}

/// The PRs that were open in `old` and are merged or gone in `new`. An open row has a `branch`; a merged row has none.
#[must_use]
pub(crate) fn landed(old: &[Value], new: &[Value]) -> Vec<Landed> {
    old.iter()
        .filter(|row| is_open(row))
        .filter_map(|row| {
            let key = key_of(row)?;
            let branch = row.get("branch")?.as_str()?.to_owned();
            let still_open = new
                .iter()
                .any(|next| is_open(next) && key_of(next).as_ref() == Some(&key));
            let repo = row.get("repo")?.as_str()?.to_owned();
            (!still_open).then_some(Landed { repo, branch })
        })
        .collect()
}

/// The workspaces whose top cache (`branches`: repo folder to branch) names a landed PR's branch in its repo.
#[must_use]
pub(crate) fn workspaces_of(root: &Path, gone: &[Landed]) -> Vec<String> {
    if gone.is_empty() {
        return Vec::new();
    }
    let Ok(dir) = std::fs::read_dir(meta_dir(root).join("top")) else {
        return Vec::new();
    };
    let mut out: Vec<String> = dir
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let ws = name.strip_suffix(".json")?.to_owned();
            let top: Value =
                serde_json::from_str(&std::fs::read_to_string(entry.path()).ok()?).ok()?;
            let branches = top.get("branches")?.as_object()?;
            let hit = branches.iter().any(|(folder, branch)| {
                gone.iter().any(|pr| {
                    branch.as_str() == Some(pr.branch.as_str())
                        && pr
                            .repo
                            .rsplit('/')
                            .next()
                            .is_some_and(|short| short.eq_ignore_ascii_case(folder))
                })
            });
            hit.then_some(ws)
        })
        .collect();
    out.sort();
    out
}

/// The rows of the cached @prs list (`<meta>/prlist-prs.json`); none when it cannot be read.
#[must_use]
pub(crate) fn cached_rows(root: &Path) -> Vec<Value> {
    std::fs::read_to_string(meta_dir(root).join("prlist-prs.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|cache| cache.get("rows")?.as_array().cloned())
        .unwrap_or_default()
}

/// `watch.landed-refresh` of the root config; on unless it is `false`.
#[must_use]
pub(crate) fn enabled(root: &Path) -> bool {
    ob_config::load_root_layers(&root.join(ob_config::ROOT_CONFIG_FILE))
        .ok()
        .and_then(|layers| layers.to_json().pointer("/watch/landedRefresh")?.as_bool())
        .unwrap_or(true)
}

/// The `ws` of a `/gh/invalidate` query, when it is a plain workspace name.
#[must_use]
pub(crate) fn ws_of(query: &str) -> Option<String> {
    query
        .split('&')
        .find_map(|part| part.strip_prefix("ws="))
        .filter(|ws| {
            !ws.is_empty()
                && ws
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        })
        .map(str::to_owned)
}

/// Whether a gh write at `now` should refresh a cache that is `age_ms` old.
#[must_use]
pub(crate) const fn write_due(age_ms: i64) -> bool {
    age_ms >= WRITE_GAP_MS
}

/// Force a refresh of each workspace's top cache and publish it, each on its own task so the caller is not held.
pub(crate) fn kick(core: &std::sync::Arc<Core>, workspaces: Vec<String>) {
    for ws in workspaces {
        let core = std::sync::Arc::clone(core);
        tokio::spawn(async move {
            if let Some(top) = core.top() {
                let path = format!("/refresh/top/{ws}");
                let _served =
                    crate::top_run::answer(top, core.events(), &path, Some("force=1")).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn open(repo: &str, number: u64, branch: &str) -> Value {
        json!({ "repo": repo, "number": number, "branch": branch })
    }

    fn merged(repo: &str, number: u64) -> Value {
        json!({ "repo": repo, "number": number, "merged": true })
    }

    fn pr(repo: &str, branch: &str) -> Landed {
        Landed {
            repo: repo.to_owned(),
            branch: branch.to_owned(),
        }
    }

    #[test]
    fn an_open_pr_that_merged_or_vanished_has_landed() {
        let old = [
            open("o/app", 1, "feat/a"),
            open("o/app", 2, "feat/b"),
            open("o/app", 3, "feat/c"),
        ];
        let new = [merged("o/app", 1), open("o/app", 3, "feat/c")];

        assert_eq!(
            landed(&old, &new),
            vec![pr("o/app", "feat/a"), pr("o/app", "feat/b")]
        );
    }

    #[test]
    fn a_pr_open_on_both_sides_or_new_on_the_list_has_not_landed() {
        let old = [open("o/app", 1, "feat/a"), merged("o/app", 9)];
        let new = [open("O/App", 1, "feat/a"), open("o/app", 4, "feat/z")];

        assert_eq!(landed(&old, &new), Vec::<Landed>::new());
    }

    #[test]
    fn workspaces_are_found_by_repo_folder_and_branch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let top = meta_dir(dir.path()).join("top");
        std::fs::create_dir_all(&top).expect("top");
        let write = |ws: &str, body: Value| {
            std::fs::write(top.join(format!("{ws}.json")), body.to_string()).expect("write");
        };
        write("w1", json!({ "branches": { "app": "feat/a" } }));
        write("w2", json!({ "branches": { "app": "feat/other" } }));
        write("w3", json!({ "branches": { "docs": "feat/a" } }));
        write("w4", json!({ "headline": "no branches" }));

        assert_eq!(
            workspaces_of(dir.path(), &[pr("o/App", "feat/a")]),
            vec!["w1".to_owned()]
        );
        assert_eq!(workspaces_of(dir.path(), &[]), Vec::<String>::new());
    }

    #[test]
    fn the_ws_of_a_query_is_a_plain_name_or_none() {
        assert_eq!(ws_of("repo=a/b&ws=w-1&numbers=3"), Some("w-1".to_owned()));
        assert_eq!(ws_of("ws=a%20b"), None);
        assert_eq!(ws_of("numbers=3"), None);
    }

    #[test]
    fn a_write_refreshes_only_once_the_gap_has_passed() {
        assert!(!write_due(WRITE_GAP_MS - 1));
        assert!(write_due(WRITE_GAP_MS));
    }

    #[test]
    fn the_refresh_is_on_unless_the_root_config_turns_it_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(enabled(dir.path()));
        std::fs::write(
            dir.path().join(ob_config::ROOT_CONFIG_FILE),
            "watch:\n  landed-refresh: false\n",
        )
        .expect("config");
        assert!(!enabled(dir.path()));
    }
}
