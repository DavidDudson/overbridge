//! Copilot behind the comment reviewer port, where its comments on a PR dedupe the panel's findings, and behind the
//! review bot port.

mod request;

use jiff::Timestamp;
use ob_prlist::{ReviewBot, ReviewerView};
use ob_review::CommentReviewer;
use serde_json::{Map, Value};

pub const REVIEWER: CommentReviewer = CommentReviewer {
    id: "copilot",
    name: "Copilot",
    login: "copilot",
    duplicate: "copilot-duplicate",
};

/// The Copilot PR reviewer on a PR.
pub const BOT: ReviewBot = ReviewBot {
    id: "copilot",
    name: "Copilot",
    advisory: false,
    status: copilot,
    classifier: None,
    requester: Some(request::REQUESTER),
};

#[expect(clippy::unnecessary_wraps, reason = "a `Status` may return `None`")]
/// Copilot has no check of its own, so its state is its review: landed, requested and pending, or neither.
fn copilot(view: &ReviewerView, pr: &str, _now: Timestamp) -> Option<Map<String, Value>> {
    if let Some(row) = view
        .latest_reviews
        .iter()
        .find(|row| BOT.matches(row.author.login_text()))
    {
        return Some(BOT.row(row.verdict(), row.url.as_deref().unwrap_or(pr), None));
    }
    let asked = view.review_requests.iter().any(|row| {
        BOT.matches(&format!(
            "{} {}",
            row.login.as_deref().unwrap_or(""),
            row.name.as_deref().unwrap_or("")
        ))
    });
    Some(BOT.row(if asked { "reviewing" } else { "none" }, pr, None))
}
