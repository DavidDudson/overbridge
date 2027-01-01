//! The claims and default branches a finish check reads.

use std::path::Path;
use std::time::Duration;

use ob_git::RepoSpec;
use ob_proto::state_view::{StateError, Workspaces};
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

/// The claims of `ws` in a parsed `state.json`; none without the workspace or its `repos`.
///
/// # Errors
/// The state is damaged on the way to a claim or its branch.
pub fn claims_of(state: &Value, ws: &str) -> Result<Option<Vec<Claim>>, StateError> {
    let Some(record) = Workspaces::of(state)?
        .record(ws)?
        .filter(|record| record.has("repos"))
    else {
        return Ok(None);
    };

    record
        .claims()?
        .into_iter()
        .map(|claim| {
            Ok(Claim {
                repo: claim.repo().to_owned(),
                branch: claim.branch()?.map(str::to_owned),
            })
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_damaged_state_is_an_error_not_an_absent_claim() {
        for (state, want) in [
            (json!(null), "state.json: expected a mapping, got null"),
            (
                json!({"workspaces": {"w": 1}}),
                "state.json: workspaces.w is a number, not a mapping",
            ),
            (
                json!({"workspaces": {"w": {"repos": {"app": "x"}}}}),
                "state.json: workspaces.w.repos.app is a string, not a mapping",
            ),
            (
                json!({"workspaces": {"w": {"repos": {"app": {"branch": 7}}}}}),
                "state.json: workspaces.w.repos.app.branch is a number, not a string",
            ),
        ] {
            let got = claims_of(&state, "w").map_err(|fault| fault.to_string());

            assert_eq!(got, Err(want.to_owned()), "{state}");
        }
    }
}
