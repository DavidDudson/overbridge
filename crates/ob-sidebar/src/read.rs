//! What the pane reads each poll, as pure rules over what was read.

use std::collections::HashSet;
use std::hash::BuildHasher;

use ob_state::Limits;

use crate::finished::Finished;

/// The most records listed under the cards.
const RECENTLY_FINISHED_MAX: usize = 5;
const REMOVED: &str = "removed";

/// The limits in the text of `limits.json`; none when it is not a JSON object.
#[must_use]
pub fn parse_limits(text: &str) -> Option<Limits> {
    Limits::from_value(&serde_json::from_str(text).ok()?)
}

/// The last removals still gone, newest first and one per workspace.
#[must_use]
pub fn recently_finished<S: BuildHasher>(
    log: &[Finished],
    live: &HashSet<String, S>,
) -> Vec<Finished> {
    let mut seen: HashSet<&str> = HashSet::new();

    log.iter()
        .rev()
        .filter(|record| record.outcome.as_deref() == Some(REMOVED) && !live.contains(&record.ws))
        .filter(|record| seen.insert(record.ws.as_str()))
        .take(RECENTLY_FINISHED_MAX)
        .cloned()
        .collect()
}
