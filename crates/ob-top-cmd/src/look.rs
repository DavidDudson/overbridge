//! The marks and colours of PR statuses and reviewers.

use ob_termtext::{Color, strip_control};

use crate::model::{Item, Reviewer, ReviewerState, Status};

pub(crate) const OK: &str = "\u{f05e0}";
pub(crate) const ALERT: &str = "\u{f0028}";
pub(crate) const PENDING: &str = "\u{f0996}";
pub(crate) const OFF: &str = "\u{f0765}";
pub(crate) const MERGED: &str = "\u{f062d}";
pub(crate) const DONE: &str = "\u{f012c}";
pub(crate) const TERMINAL: &str = "\u{f018d}";
pub(crate) const DIFF: &str = "\u{f08aa}";
pub(crate) const CLIPBOARD: &str = "\u{f014d}";
pub(crate) const EDIT: &str = "\u{f03eb}";
pub(crate) const BROOM: &str = "\u{f00e2}";
const FAIL: &str = "\u{f0159}";
const UNKNOWN: &str = "\u{f0766}";
const BLOCKED: &str = "\u{f0376}";
const FLASH: &str = "\u{f0241}";
const COMMENTS: &str = "\u{f0188}";
const LIMITED: &str = "\u{f073a}";

/// The mark and colour of a PR link in `status`.
pub(crate) const fn status_look(status: Status) -> (&'static str, Color) {
    match status {
        Status::Merged => (MERGED, Color::Purple),
        Status::Mergeable => (OK, Color::Green),
        Status::Failing => (FAIL, Color::Red),
        Status::Conflict => (FLASH, Color::Red),
        Status::Pending => (PENDING, Color::Yellow),
        Status::Blocked => (BLOCKED, Color::Blue),
        Status::Closed => (OFF, Color::Grey),
        Status::Unknown => (UNKNOWN, Color::Grey),
    }
}

/// The mark and colour of a reviewer in `state`.
pub(crate) const fn reviewer_look(state: ReviewerState) -> (&'static str, Color) {
    match state {
        ReviewerState::Reviewing => (PENDING, Color::Yellow),
        ReviewerState::Reviewed => (OK, Color::Green),
        ReviewerState::Changes | ReviewerState::Failed => (ALERT, Color::Red),
        ReviewerState::Comments => (COMMENTS, Color::Blue),
        ReviewerState::Limited => (LIMITED, Color::Yellow),
        ReviewerState::Skipped | ReviewerState::Nothing => (UNKNOWN, Color::Grey),
    }
}

/// A reviewer button's text: its mark, name and detail.
pub(crate) fn reviewer_label(reviewer: &Reviewer) -> String {
    let (icon, _) = reviewer_look(reviewer.state);

    match reviewer.detail.as_deref() {
        Some(detail) if !detail.is_empty() => format!("{icon} {} {detail}", reviewer.name),
        Some(_) | None => format!("{icon} {}", reviewer.name),
    }
}

/// A work item button's text: the id, the status in brackets and the title when known.
pub(crate) fn item_label(item: &Item) -> String {
    let id = strip_control(&item.id);
    let status = strip_control(&item.status);
    let title = strip_control(&item.title);
    let status = if status.is_empty() {
        String::new()
    } else {
        format!(" ({status})")
    };
    let title = if title.is_empty() {
        String::new()
    } else {
        format!(": {title}")
    };

    format!("{id}{status}{title}")
}
