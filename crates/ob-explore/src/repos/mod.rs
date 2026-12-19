//! The registered repos, where a pane starts among them, and a repo's default branch (`exploreRepos` in the deleted `src/explore.ts`).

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

/// Where a pane starts in `repos`: on the repo whose panel is open, else the first. The pick itself lives in the pane (and in tmux's open
/// panel), never in a file, so a second explore pane or frontend choosing another repo moves nothing here.
pub(crate) fn initial_selection(repos: &[String], open: Option<&str>) -> usize {
    open.and_then(|wanted| repos.iter().position(|repo| repo == wanted))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
