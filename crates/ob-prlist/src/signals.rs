//! What a bot's classifier reads off a PR and the state it answers with. An advisory bot gates nothing.

use jiff::{SignedDuration, Timestamp};

/// A comment the bot wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotComment<'text> {
    pub body: &'text str,
    pub created_at: &'text str,
}

/// A review the bot submitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotReview<'text> {
    /// Its state was `CHANGES_REQUESTED`.
    pub changes_requested: bool,
    pub submitted_at: &'text str,
}

/// The check run or commit status of the head commit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotCheck<'text> {
    /// Empty for a commit status.
    pub status: &'text str,
    /// Check run conclusion.
    pub conclusion: &'text str,
    /// Commit status state.
    pub state: &'text str,
    pub started_at: &'text str,
}

/// Everything a classifier reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotSignals<'text> {
    /// Oldest first.
    pub comments: &'text [BotComment<'text>],
    /// Oldest first.
    pub reviews: &'text [BotReview<'text>],
    pub check: Option<BotCheck<'text>>,
}

/// Where a bot's review stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotState {
    /// It reviewed, or its check passed.
    Reviewed { changes_requested: bool },
    /// Still inside the pending window.
    Pending,
    RateLimited {
        /// The text of "available in ...", when it gave one.
        wait: Option<String>,
    },
    /// A draft, no files or too many files.
    Skipped,
    /// Its reviews are paused on this PR.
    Paused,
    /// The review failed or was cancelled.
    Failed,
    /// It never showed up, or stayed pending past the window.
    Absent,
}

impl BotState {
    /// Only when it has not answered at all.
    #[must_use]
    pub const fn can_request_review(&self) -> bool {
        matches!(self, Self::Absent)
    }

    #[must_use]
    pub const fn is_exhausted(&self) -> bool {
        matches!(self, Self::RateLimited { .. })
    }
}

/// How a bot's signals are read into a [`BotState`].
#[derive(Debug, Clone, Copy)]
pub struct Classifier {
    /// A check still running after the window reads as [`BotState::Absent`].
    pub classify: fn(&BotSignals<'_>, Timestamp, SignedDuration) -> BotState,
    /// The window when nothing configures one.
    pub pending: SignedDuration,
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn only_an_absent_bot_can_be_asked() {
        assert_eq!(BotState::Absent.can_request_review(), true);
        assert_eq!(BotState::Pending.can_request_review(), false);
        assert_eq!(
            BotState::RateLimited { wait: None }.can_request_review(),
            false
        );
        assert_eq!(BotState::Skipped.can_request_review(), false);
    }
}
