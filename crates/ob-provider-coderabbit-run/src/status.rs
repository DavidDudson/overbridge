//! The `CodeRabbit` PR reviewer's status on a PR.

use jiff::Timestamp;
use ob_prlist::{
    Author, BotCheck, BotComment, BotReview, BotSignals, BotState, Classifier, Comment, ReviewBot,
    ReviewerView,
};
use serde_json::{Map, Value};

use crate::classify::{DEFAULT_PENDING, RATE_LIMIT_MARKER, classify, short_duration};

/// `CodeRabbit` on a PR. It is advisory: nothing gates on it.
pub const BOT: ReviewBot = ReviewBot {
    id: "coderabbit",
    name: "CodeRabbit",
    advisory: true,
    status: code_rabbit,
    classifier: Some(Classifier {
        classify,
        pending: DEFAULT_PENDING,
    }),
    requester: Some(crate::request::REQUESTER),
};

/// `CodeRabbit` reports through a check and a summary comment; [`classify`] reads both. None when it never showed up.
fn code_rabbit(view: &ReviewerView, pr: &str, now: Timestamp) -> Option<Map<String, Value>> {
    let ours = |author: &Author| BOT.matches(author.login_text());
    let mut comments: Vec<&Comment> = view
        .comments
        .iter()
        .filter(|row| ours(&row.author))
        .collect();
    comments.sort_by(|left, right| left.created_at.cmp(&right.created_at));
    let comment_rows: Vec<BotComment<'_>> = comments
        .iter()
        .map(|row| BotComment {
            body: row.body.as_deref().unwrap_or(""),
            created_at: row.created_at.as_deref().unwrap_or(""),
        })
        .collect();
    let review = view.latest_reviews.iter().find(|row| ours(&row.author));
    let review_rows: Vec<BotReview<'_>> = review
        .iter()
        .map(|row| BotReview {
            changes_requested: row.state.as_deref() == Some("CHANGES_REQUESTED"),
            submitted_at: row.submitted_at.as_deref().unwrap_or(""),
        })
        .collect();
    let check = view
        .checks
        .iter()
        .find(|check| BOT.matches(check.label().unwrap_or("")));
    let check_row = check.map(|row| BotCheck {
        status: row.status.as_deref().unwrap_or(""),
        conclusion: row.conclusion.as_deref().unwrap_or(""),
        state: row.state.as_deref().unwrap_or(""),
        started_at: row.started_at.as_deref().unwrap_or(""),
    });
    let state = classify(
        &BotSignals {
            comments: &comment_rows,
            reviews: &review_rows,
            check: check_row,
        },
        now,
        DEFAULT_PENDING,
    );
    let check_url = check
        .and_then(|row| row.details_url.as_deref().or(row.target_url.as_deref()))
        .unwrap_or(pr);
    let (name, url, detail) = match &state {
        BotState::Reviewed { changes_requested } => (
            if *changes_requested {
                "changes"
            } else {
                "reviewed"
            },
            review
                .and_then(|row| row.url.as_deref())
                .unwrap_or(check_url),
            None,
        ),
        BotState::RateLimited { wait } => (
            "limited",
            comments
                .iter()
                .rfind(|row| {
                    row.body
                        .as_deref()
                        .is_some_and(|body| body.contains(RATE_LIMIT_MARKER))
                })
                .and_then(|row| row.url.as_deref())
                .unwrap_or(pr),
            wait.as_deref().map(short_duration),
        ),
        BotState::Pending => ("reviewing", check_url, None),
        BotState::Skipped => ("skipped", check_url, None),
        BotState::Paused => ("skipped", check_url, Some("paused".to_owned())),
        BotState::Failed => ("failed", check_url, None),
        BotState::Absent => return None,
    };
    Some(BOT.row(name, url, detail))
}

#[cfg(test)]
mod tests {
    use ob_prlist::{Bots, Review, Unresolved};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn user(login: &str) -> Author {
        Author {
            login: Some(login.to_owned()),
            kind: None,
        }
    }

    fn now() -> Timestamp {
        "2026-01-03T00:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_rate_limit_comment_newer_than_the_review_reads_its_wait_in_short_form() {
        let view = ReviewerView {
            comments: vec![Comment {
                author: user("coderabbitai"),
                body: Some(
                    "rate limited by coderabbit.ai. Available in 1 hour and 2 minutes **x**"
                        .to_owned(),
                ),
                created_at: Some("2026-01-02T00:00:00Z".to_owned()),
                url: Some("c".to_owned()),
            }],
            latest_reviews: vec![Review {
                author: user("coderabbitai"),
                submitted_at: Some("2026-01-01T00:00:00Z".to_owned()),
                ..Review::default()
            }],
            ..ReviewerView::default()
        };

        assert_eq!(
            Bots(&[BOT]).statuses(&view, "pr", now())[0],
            json!({"name":"CodeRabbit","state":"limited","url":"c","detail":"1h 2m"})
        );
    }

    #[test]
    fn a_silent_rabbit_is_left_out() {
        let view = ReviewerView {
            unresolved: Unresolved::from_iter([(BOT, 1)]),
            ..ReviewerView::default()
        };

        assert_eq!(
            Bots(&[BOT]).statuses(&view, "pr", now()),
            Vec::<Value>::new()
        );
    }
}
