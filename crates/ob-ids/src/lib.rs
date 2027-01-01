//! Identifiers as types: a function that takes a workspace takes `WorkspaceName`, not `&str`.
//!
//! Each value is validated once, where text enters the program (`FromStr` or `TryFrom`); after that the type is the
//! proof. Fields are private, no `Deref`.

mod error;
mod github;
mod id;
mod item;
mod path;
mod rules;
mod slug;

pub use error::IdError;
pub use github::{
    GithubName, GithubOwner, GithubRepo, GithubTarget, GithubUrl, GithubUrlError, WatchKeys,
};
pub use id::{BranchName, IssueNumber, PrNumber, RepoName, SessionId, WorkspaceName};
pub use item::{is_jira_project, is_project_key};
pub use path::{AbsPath, PathError, RelPath};
pub use slug::RepoSlug;
