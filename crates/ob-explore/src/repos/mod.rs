//! The registered repos, the one picked last, and a repo's default branch (`exploreRepos`, `readSelected` and `writeSelected` in `src/explore.ts`).

use std::path::Path;
use std::time::Duration;

use ob_git::{RepoSpec, default_branch};

/// How long the probe of a bare repo's HEAD may take.
const PROBE_LIMIT: Duration = Duration::from_secs(10);

fn repos_table(root: &Path) -> toml::Table {
    std::fs::read_to_string(root.join("repos.toml"))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

/// The registered repos, by name.
pub(crate) fn repo_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = repos_table(root)
        .get("repos")
        .and_then(toml::Value::as_table)
        .map_or_default(|repos| repos.keys().cloned().collect());

    names.sort();

    names
}

/// The branch a checkout of `repo` follows, for the line shown while it is made.
pub(crate) fn branch_of(root: &Path, repo: &str) -> String {
    let table = repos_table(root);
    let entry = table
        .get("repos")
        .and_then(toml::Value::as_table)
        .and_then(|repos| repos.get(repo))
        .and_then(toml::Value::as_table);
    let text = |key: &str| {
        entry
            .and_then(|fields| fields.get(key))
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
    };
    let spec = RepoSpec {
        name: repo.to_owned(),
        url: text("url").unwrap_or_default(),
        default_branch: text("default_branch"),
    };

    default_branch(root, &spec, PROBE_LIMIT).unwrap_or_else(|_| "its default branch".to_owned())
}

/// The repo picked last, so a restarted pane opens on it.
pub(crate) fn read_selected(meta: &Path) -> Option<String> {
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(meta.join("explore.json")).ok()?).ok()?;

    raw.get("repo")?.as_str().map(str::to_owned)
}

pub(crate) fn write_selected(meta: &Path, repo: &str) {
    // a pick that cannot be remembered only costs the next start its place in the list
    std::fs::create_dir_all(meta).unwrap_or_default();
    std::fs::write(
        meta.join("explore.json"),
        format!("{}\n", serde_json::json!({ "repo": repo })),
    )
    .unwrap_or_default();
}

#[cfg(test)]
mod tests;
