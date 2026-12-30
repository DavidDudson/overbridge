//! The findings a workspace's review panels stored, for the window and the sidebar's counts.

use ob_findings::feedback::{Item, Outcome, items};
use ob_proto::gui::{Feedback, FeedbackCounts, FeedbackItem, FeedbackState};
use serde::Deserialize;
use serde_json::Value;

/// Bots and people are listed elsewhere.
const PANEL: &str = "panel";

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    /// The repo folders the workspace claims.
    #[serde(default)]
    pub repos: Vec<String>,
    /// The lines of the workspace's findings file.
    #[serde(default)]
    pub records: Vec<Value>,
}

fn panel(records: &[Value]) -> impl Iterator<Item = Item> {
    items(records)
        .into_iter()
        .filter(|item| item.source == PANEL)
}

fn row(item: Item, only: Option<&str>) -> FeedbackItem {
    let (state, fix, reason) = match item.outcome {
        Outcome::Open { reason } => (FeedbackState::Open, None, reason),
        Outcome::Fixed { sha } => (FeedbackState::Fixed, sha, None),
        Outcome::Skipped { reason } => (FeedbackState::Skipped, None, reason),
    };

    FeedbackItem {
        id: item.id,
        source: item.source,
        reviewer: item.reviewer,
        severity: item.severity,
        file: item.file,
        line: item.line,
        summary: item.summary,
        detail: item.detail,
        repo: item.repo.or_else(|| only.map(str::to_owned)),
        origin: item.sha,
        state,
        fix,
        reason,
    }
}

#[must_use]
pub fn feedback(input: Input) -> Feedback {
    let only = match input.repos.as_slice() {
        [only] => Some(only.as_str()),
        _ => None,
    };
    let items = panel(&input.records).map(|item| row(item, only)).collect();

    Feedback {
        ws: input.ws,
        items,
    }
}

/// None with no finding.
#[must_use]
pub fn counts(records: &[Value]) -> Option<FeedbackCounts> {
    let counts = panel(records).fold(FeedbackCounts::default(), |counts, item| {
        match item.outcome {
            Outcome::Open { .. } => FeedbackCounts {
                open: counts.open.saturating_add(1),
                ..counts
            },
            Outcome::Fixed { .. } | Outcome::Skipped { .. } => FeedbackCounts {
                settled: counts.settled.saturating_add(1),
                ..counts
            },
        }
    });

    (counts != FeedbackCounts::default()).then_some(counts)
}
