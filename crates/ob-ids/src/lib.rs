//! Identifiers as types: a function that takes a workspace takes `WorkspaceName`, not `&str`.
//!
//! Each value is validated once, where text enters the program (`FromStr` or `TryFrom`); after that the type is the
//! proof. Fields are private, no `Deref`.

mod error;
mod github;
mod id;
mod path;
mod rules;

pub use error::IdError;
pub use github::{
    GithubName, GithubOwner, GithubRepo, GithubTarget, GithubUrl, GithubUrlError, github_slug,
    watched_keys,
};
pub use id::{BranchName, IssueNumber, PrNumber, RepoName, SessionId, WorkspaceName};
pub use path::{AbsPath, PathError, RelPath};
