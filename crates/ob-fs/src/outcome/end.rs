//! How a workspace ended: taken at removal, which deletes what the step list is derived from.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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

/// One answered question. The wording lives only in 0600 files: never copy it into history, stats or perf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub at: u64,
    pub question: String,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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
    /// The questions the user answered, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
    /// Absent when the steps could not be read.
    pub steps: Vec<EndStep>,
    /// The repos it held.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    /// Its ticket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// What start-again needs; absent for a workspace that cannot be started again, or recorded before this was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<Restart>,
    /// Totals of its history, which is trimmed later.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
}

/// What the workspace held and how its agent ran.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Restart {
    /// One per repo, in the order the workspace held them: the agent ran in the first.
    pub claims: Vec<EndClaim>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// A review, admin or orchestration workspace: only its kind is recorded.
    pub never: bool,
    /// It was started with `--local-dir`.
    #[serde(default)]
    pub local_dir: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EndClaim {
    pub repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Cost {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_ms: Option<u64>,
    /// On a prompt, a question or the next turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u64>,
    /// Percent of the context window in use at the last reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_pct: Option<u64>,
}

impl End {
    fn bounded(mut self) -> Self {
        self.title = self.title.as_deref().map(clipped);
        self.reason = self.reason.as_deref().map(clipped);
        self.follow_ups.truncate(MAX_ITEMS);
        // the newest decisions are the ones that stood
        let extra = self.answers.len().saturating_sub(MAX_ITEMS);
        self.answers.drain(..extra);
        for answer in &mut self.answers {
            answer.question = clipped(&answer.question);
            answer.answer = clipped(&answer.answer);
            answer.note = answer.note.as_deref().map(clipped);
        }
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
