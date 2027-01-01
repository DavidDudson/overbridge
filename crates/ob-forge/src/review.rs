//! A pull request's pending review and the line comments on it.

/// Runs one GraphQL request and gives the reply body.
pub type Graphql<'a> = &'a dyn Fn(&str, serde_json::Value) -> Result<serde_json::Value, String>;

/// A comment on one line, or on the lines from `start` to `line` of one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineComment<'a> {
    pub path: &'a str,
    pub body: &'a str,
    pub line: u64,
    pub start: Option<u64>,
    /// `start` is on the removed side.
    pub start_left: bool,
    /// On the removed side.
    pub left: bool,
}

/// The pull request and, when the viewer has one, their pending review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub pr: String,
    pub review: Option<PendingReview>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReview {
    pub id: String,
    pub comments: u64,
    /// The first 100 of them.
    pub notes: Vec<PendingNote>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingNote {
    pub path: String,
    pub body: String,
    pub line: u64,
    pub sha: Option<String>,
}
