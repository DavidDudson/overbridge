//! Identifiers as types. A function that takes a workspace takes `WorkspaceName`, not `&str`.
//! Each value is validated once, where text enters the program (`FromStr` or `TryFrom`); after
//! that the type is the proof. Fields are private and there is no `Deref`.

#![deny(clippy::arithmetic_side_effects)]

mod error;
mod id;
mod path;
mod rules;

pub use error::IdError;
pub use id::{BranchName, IssueNumber, PrNumber, RepoName, SessionId, WorkspaceName};
pub use path::{AbsPath, PathError, RelPath};
