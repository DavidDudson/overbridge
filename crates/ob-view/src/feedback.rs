//! The findings stored for a workspace, for the window and the sidebar's counts.

use ob_findings::feedback::{Item, Outcome, items};
use ob_proto::gui::{
    Feedback, FeedbackCategory, FeedbackCounts, FeedbackItem, FeedbackRecommend, FeedbackState,
};
use serde::Deserialize;
use serde_json::Value;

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

/// A triaged or reviewer's own category; else a question when the text ends as one.
fn category(stated: &str, detail: &str) -> FeedbackCategory {
    match stated.to_ascii_lowercase().as_str() {
        "bug"
        | "correctness"
        | "potential issue"
        | "failure-paths"
        | "database"
        | "production-protector" => FeedbackCategory::Bug,
        "security" | "github-actions" => FeedbackCategory::Security,
        "design"
        | "architecture"
        | "refactor suggestion"
        | "structure"
        | "performance"
        | "rust-best-practice"
        | "ui"
        | "ui-input" => FeedbackCategory::Design,
        "test" | "tests" => FeedbackCategory::Test,
        "docs" | "skills" => FeedbackCategory::Docs,
        "style" | "nitpick" | "readability" => FeedbackCategory::Style,
        "question" | "verification" => FeedbackCategory::Question,
        "" if detail.trim_end().ends_with('?') => FeedbackCategory::Question,
        _ => FeedbackCategory::Other,
    }
}

/// What triage said; untriaged, only a rated finding is taken as one to fix, and nothing is ever declined.
fn recommend(said: Option<&str>, severity: &str, category: FeedbackCategory) -> FeedbackRecommend {
    match (said, category, severity) {
        (Some("fix"), ..) => FeedbackRecommend::Fix,
        (Some("decline"), ..) => FeedbackRecommend::Decline,
        (Some("ask"), ..) => FeedbackRecommend::Ask,
        (Some("reply"), ..) | (_, FeedbackCategory::Question, _) | (_, _, "future") => {
            FeedbackRecommend::Reply
        }
        (_, _, "change-requested" | "nit") => FeedbackRecommend::Fix,
        _ => FeedbackRecommend::Ask,
    }
}

fn row(item: Item, only: Option<&str>) -> FeedbackItem {
    let (state, fix, reason) = match item.outcome {
        Outcome::Open => (FeedbackState::Open, None, None),
        Outcome::NeedsHuman => (FeedbackState::NeedsHuman, None, None),
        Outcome::Fixed { sha } => (FeedbackState::Fixed, sha, None),
        Outcome::Skipped { reason } => (FeedbackState::Skipped, None, reason),
    };

    let kind = category(&item.category, &item.detail);
    let (by, note, how) = item
        .decision
        .map_or((None, None, None), |made| (made.by, made.note, made.how));
    let advised = recommend(item.recommend.as_deref(), &item.severity, kind);

    FeedbackItem {
        category: Some(kind),
        recommend: Some(advised),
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
        by,
        note,
        how,
    }
}

#[must_use]
pub fn feedback(input: Input) -> Feedback {
    let only = match input.repos.as_slice() {
        [only] => Some(only.as_str()),
        _ => None,
    };
    let items = items(&input.records)
        .into_iter()
        .map(|item| row(item, only))
        .collect();

    Feedback {
        ws: input.ws,
        items,
    }
}

/// None with no finding.
#[must_use]
pub fn counts(records: &[Value]) -> Option<FeedbackCounts> {
    let counts = items(records)
        .into_iter()
        .fold(FeedbackCounts::default(), |counts, item| {
            match item.outcome {
                Outcome::Open | Outcome::NeedsHuman => FeedbackCounts {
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

#[cfg(test)]
mod tests {
    use super::{FeedbackCategory, category};

    #[test]
    fn panel_slugs_read_as_categories() {
        let cases = [
            ("failure-paths", FeedbackCategory::Bug),
            ("github-actions", FeedbackCategory::Security),
            ("rust-best-practice", FeedbackCategory::Design),
            ("skills", FeedbackCategory::Docs),
            ("readability", FeedbackCategory::Style),
            ("ac-check", FeedbackCategory::Other),
        ];

        for (slug, expected) in cases {
            assert_eq!(category(slug, ""), expected, "{slug}");
        }
    }
}
