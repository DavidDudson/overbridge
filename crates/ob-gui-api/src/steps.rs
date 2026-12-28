//! The steps a workspace's work owes, as the card, its hover card and the workspace pane draw them.

/// Where one step is. A step the work does not owe is never listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepMark {
    Pending,
    Running,
    Done,
    Failed,
    Skipped,
}

impl StepMark {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    pub label: String,
    /// The CI step, which draws the workspace's CI mark.
    pub ci: bool,
    pub mark: StepMark,
    /// One line on why, or what is left.
    pub detail: Option<String>,
    /// The local checks behind it, the failing ones first.
    pub checks: Vec<StepCheck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    Passed,
    Failed,
    /// Refused as too broad, so nothing ran.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepCheck {
    pub command: String,
    pub result: StepResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepList {
    /// Steps done or skipped.
    pub done: u32,
    pub total: u32,
    /// In the order the work takes them.
    pub rows: Vec<StepRow>,
}

impl StepList {
    /// Such as `6/11`.
    #[must_use]
    pub fn count(&self) -> String {
        format!("{}/{}", self.done, self.total)
    }
}
