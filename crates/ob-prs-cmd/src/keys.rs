//! The watch keys of a row. Pure: a key returns the step the host carries out.

use crate::row::PrRow;

/// Triggers fire, the user paused it, or its nudges are flagged (`Stuck`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMark {
    Watching,
    Paused,
    Stuck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchStep {
    /// `overbridge watch` arguments and the progress to show meanwhile.
    Run {
        args: Vec<String>,
        progress: String,
    },
    Message(String),
}

/// `w` pauses or resumes, `W` wakes; none for another key or a merged row.
#[must_use]
pub fn watch_key_step(
    key: &str,
    row: Option<&PrRow>,
    mark: Option<WatchMark>,
) -> Option<WatchStep> {
    let row = row.filter(|row| !PrRow::flag(row.merged))?;
    let reference = format!("{}#{}", row.repo, row.number);
    let run = |verb: &str, progress: &str| WatchStep::Run {
        args: vec!["watch".to_owned(), verb.to_owned(), reference.clone()],
        progress: progress.to_owned(),
    };

    match (key, mark) {
        ("w", _) => Some(run("toggle", "toggling watch on")),
        ("W", Some(_)) => Some(run("wake", "waking the workspace of")),
        ("W", None) => Some(WatchStep::Message(format!(
            "{reference} is not watched, so it has no workspace to wake"
        ))),
        _ => None,
    }
}
