//! Why the light read pollers ask for (state, head, mergeability and checks) failed.

use std::fmt;

const REPO_NOT_FOUND: &str = "repo not found: ";

/// Why a light read failed. Its text crosses the server's JSON reply, and `From<String>` reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightError {
    /// The forge does not have the repo, or this login cannot see it.
    RepoNotFound(String),
    /// Any other failure.
    Failed(String),
}

impl fmt::Display for LightError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RepoNotFound(repo) => write!(out, "{REPO_NOT_FOUND}{repo}"),
            Self::Failed(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for LightError {}

impl From<String> for LightError {
    fn from(text: String) -> Self {
        text.strip_prefix(REPO_NOT_FOUND)
            .map(str::to_owned)
            .map_or(Self::Failed(text), Self::RepoNotFound)
    }
}

impl From<LightError> for String {
    fn from(error: LightError) -> Self {
        error.to_string()
    }
}
