//! The Copilot PR reviewer behind the comment reviewer port: its comments on a PR dedupe the panel's findings.

use ob_review::CommentReviewer;

pub const REVIEWER: CommentReviewer = CommentReviewer {
    id: "copilot",
    name: "Copilot",
    login: "copilot",
    duplicate: "copilot-duplicate",
};
