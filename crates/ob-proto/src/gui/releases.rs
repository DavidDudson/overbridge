//! The published releases' technical notes, as the Changelog screen reads them.

use serde::{Deserialize, Serialize};

/// The newest releases, newest first, as last read from GitHub.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Releases {
    /// Epoch ms of the last read that worked; absent before the first.
    #[serde(default, rename = "readAt", skip_serializing_if = "Option::is_none")]
    pub read_at: Option<u64>,
    pub releases: Vec<Release>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Release {
    pub tag: String,
    /// When it was published, as RFC 3339.
    pub at: String,
    pub url: String,
    /// The generated notes, in Markdown.
    pub body: String,
}
