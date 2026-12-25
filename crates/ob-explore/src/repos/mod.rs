//! The registered repos, where a pane starts among them, and a repo's default branch.

use std::path::Path;
use std::time::Duration;

use ob_git::{RepoSpec, default_branch};

/// For probing a bare repo's HEAD.
const PROBE_LIMIT: Duration = Duration::from_secs(10);

fn repos_table(root: &Path) -> toml::Table {
    std::fs::read_to_string(root.join("repos.toml"))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

pub(crate) fn repo_names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = repos_table(root)
        .get("repos")
        .and_then(toml::Value::as_table)
        .map_or_default(|repos| repos.keys().cloned().collect());

    names.sort();

    names
}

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

/// The pick lives in the pane (and in tmux's open panel), never in a file, so another explore pane or frontend moves
/// nothing here.
pub(crate) fn initial_selection(repos: &[String], open: Option<&str>) -> usize {
    open.and_then(|wanted| repos.iter().position(|repo| repo == wanted))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
