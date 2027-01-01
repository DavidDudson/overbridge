//! The two PR lists and what is cached of each.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Reviews read in one page of a list refresh.
pub const REVIEW_PAGE_SIZE: usize = 50;

/// The two PR lists in the orchestration tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrListKind {
    /// PRs you opened.
    Prs,
    /// PRs waiting for your review.
    Reviews,
}

impl PrListKind {
    /// The name used in the route and the file.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Prs => "prs",
            Self::Reviews => "reviews",
        }
    }

    /// The kind a route names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "prs" => Some(Self::Prs),
            "reviews" => Some(Self::Reviews),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrListCache {
    /// When the cache was last refreshed (read or confirmed).
    #[serde(default)]
    pub at: u64,
    /// The rows, as the pane reads them. Opaque here: the full read builds them.
    #[serde(default)]
    pub rows: Vec<Value>,
    /// Why the last read failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The probe the rows were read after: a refresh whose probe matches it keeps the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// When the rows were last read in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_at: Option<u64>,
    /// Who `gh` is signed in as, for the reviews list: the login its read searched for, kept for a pane that must not ask `gh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}
