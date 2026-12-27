//! The turn that asked for each check run, joined from the stored `turn` records.

use crate::record::{Check, Record, TurnCategory};

/// A check whose turn has no record: it never ended, or it predates the records.
pub(crate) const UNKNOWN: &str = "unknown";

/// One workspace's turn records, oldest first, one per turn.
pub(crate) struct Turns<'a>(Vec<&'a TurnCategory>);

impl<'a> Turns<'a> {
    pub(crate) fn of(records: impl IntoIterator<Item = &'a Record>) -> Self {
        let mut turns: Vec<&TurnCategory> = records
            .into_iter()
            .filter_map(|record| {
                let Record::Turn(turn) = record else {
                    return None;
                };
                Some(turn)
            })
            .collect();

        // a turn that stopped twice has two lines; the later stop saw more of it
        turns.sort_by(|left, right| {
            left.started_at
                .total_cmp(&right.started_at)
                .then(right.at.total_cmp(&left.at))
        });
        turns.dedup_by(|later, first| later.started_at.total_cmp(&first.started_at).is_eq());
        Self(turns)
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The category of the turn that was running when `check` was asked for.
    pub(crate) fn category(&self, check: &Check) -> &'a str {
        let asked = check.at - check.run_ms - check.queued_ms;
        let started = self.0.partition_point(|turn| turn.started_at <= asked);

        started
            .checked_sub(1)
            .and_then(|last| self.0.get(last))
            .filter(|turn| asked <= turn.at)
            .map_or(UNKNOWN, |turn| turn.category.as_str())
    }
}
