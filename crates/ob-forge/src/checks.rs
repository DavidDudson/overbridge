//! A PR's checks as rows, and how a failed one is classed.

use serde::{Deserialize, Serialize};

/// `gh pr checks`'s buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckBucket {
    /// Succeeded.
    Pass,
    /// Failed.
    Fail,
    /// Not finished.
    Pending,
    /// Skipped or neutral.
    Skipping,
    /// Cancelled.
    Cancel,
}

/// One check as `gh pr checks --json name,state,bucket,link` prints it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRow {
    /// Check name.
    pub name: String,
    /// Conclusion once it has one, else status.
    pub state: String,
    /// The bucket of `state`.
    pub bucket: CheckBucket,
    /// Where to read it.
    pub link: String,
}

/// How a failed check is classed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailClass {
    /// Its log reads as infrastructure: worth a rerun.
    Infra,
    /// A real failure.
    Fail,
    /// A cancelled run.
    Cancel,
}

/// The Actions run and job ids in a check's link (`…/actions/runs/<run>/job/<job>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunIds {
    /// Run id.
    pub run: String,
    /// Job id, when the link names one.
    pub job: Option<String>,
}
