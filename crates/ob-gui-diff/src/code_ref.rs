//! Code a list row asks the diff to show.

use std::ops::RangeInclusive;

/// A file and line range of the diff, named by what a list row knows of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRef {
    /// The repo folder, or `owner/name` on a review. Empty matches the only repo.
    pub repo: String,
    /// The PR number on a review.
    pub pr: Option<u64>,
    pub path: String,
    /// The lines count in the old side of the diff.
    pub old: bool,
    /// None shows the file alone.
    pub lines: Option<RangeInclusive<usize>>,
}

/// Why a [`CodeRef`] could not be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missed {
    File,
    Lines,
}

impl CodeRef {
    /// The sentence that says it is outside the diff.
    #[must_use]
    pub fn missed(&self, why: Missed) -> String {
        let place = match (why, &self.lines) {
            (Missed::Lines, Some(lines)) if lines.start() == lines.end() => {
                format!("{}:{}", self.path, lines.start())
            }
            (Missed::Lines, Some(lines)) => {
                format!("{}:{}-{}", self.path, lines.start(), lines.end())
            }
            (Missed::File, _) | (Missed::Lines, None) => self.path.clone(),
        };
        format!(
            "{} is outside this diff",
            place.replace(char::is_control, " ")
        )
    }
}

/// The commits of one repo a diff is read between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRange {
    pub repo: String,
    pub from: String,
    pub to: String,
}
