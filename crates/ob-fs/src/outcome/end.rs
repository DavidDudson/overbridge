//! How a workspace ended: taken at removal, which deletes what the step list is derived from.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{MAX_ITEMS, clipped, locked};
use crate::error::FsError;

/// One step as it stood at the end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndStep {
    pub key: String,
    pub label: String,
    /// `pending`, `running`, `done`, `failed`, `skipped` or `not-needed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct End {
    pub at: u64,
    pub title: Option<String>,
    /// What removed it.
    pub cause: String,
    /// Why it ended with no PR, from its cleanup mark.
    pub reason: Option<String>,
    pub follow_ups: Vec<String>,
    /// Absent when the steps could not be read.
    pub steps: Vec<EndStep>,
}

impl End {
    fn bounded(mut self) -> Self {
        self.title = self.title.as_deref().map(clipped);
        self.reason = self.reason.as_deref().map(clipped);
        self.follow_ups.truncate(MAX_ITEMS);
        self.steps.truncate(MAX_ITEMS);
        for step in &mut self.steps {
            step.reason = step.reason.as_deref().map(clipped);
        }

        self
    }
}

/// Record how `ws` ended, over any earlier ending of a workspace of that name.
///
/// # Errors
///
/// As [`super::update`].
pub fn finish(meta: &Path, ws: &str, end: End) -> Result<(), FsError> {
    let end = end.bounded();

    locked(meta, ws, |outcome| {
        outcome.updated_at = end.at;
        outcome.end = Some(end);

        true
    })
}
