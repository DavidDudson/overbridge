//! The claims and default branches a finish check reads.

use std::path::Path;
use std::time::Duration;

use ob_git::RepoSpec;
use serde_json::Value;

use crate::facts::Claim;

const BASE_LIMIT: Duration = Duration::from_secs(5);

/// The default branch `repos_toml` registers for `repo`.
#[must_use]
pub fn registered_branch(repos_toml: &str, repo: &str) -> Option<String> {
    let table: toml::Table = repos_toml.parse().ok()?;

    table
        .get("repos")?
        .get(repo)?
        .get("default_branch")?
        .as_str()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// The registered default branch, else what `probe` finds in the bare clone.
#[must_use]
pub fn base_branch(
    registered: Option<String>,
    probe: impl FnOnce() -> Option<String>,
) -> Option<String> {
    registered.or_else(probe).filter(|name| !name.is_empty())
}

/// The registered default branch, else the bare clone's HEAD.
#[must_use]
pub fn default_base(root: &Path, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join("repos.toml")).unwrap_or_default();

    base_branch(registered_branch(&text, repo), || {
        let spec = RepoSpec {
            name: repo.to_owned(),
            url: String::new(),
            default_branch: None,
        };

        ob_git::default_branch(root, &spec, BASE_LIMIT).ok()
    })
}

/// The claims of `ws` in a parsed `state.json`; none without the workspace.
#[must_use]
pub fn claims_of(state: &Value, ws: &str) -> Option<Vec<Claim>> {
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;

    Some(
        repos
            .iter()
            .map(|(repo, claim)| Claim {
                repo: repo.clone(),
                branch: claim
                    .get("branch")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect(),
    )
}
