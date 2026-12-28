//! How long each workspace took to first enter each lifecycle stage.

use crate::record::Record;
use crate::stages::{STAGE_ORDER, UNKNOWN_STAGE};

/// One workspace under its name: a `removed` record ends it, and later records start another.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Life {
    /// Its removal, else its newest record.
    end: f64,
    removed: bool,
    first: f64,
    /// The first entry into each stage, by its place in `STAGE_ORDER`.
    entered: Vec<(usize, f64)>,
}

impl Life {
    const fn starting(at: f64) -> Self {
        Self {
            end: at,
            removed: false,
            first: at,
            entered: Vec::new(),
        }
    }

    pub(crate) const fn end(&self) -> f64 {
        self.end
    }

    pub(crate) const fn removed(&self) -> bool {
        self.removed
    }

    /// The milliseconds from its first record to its first entry into the stage, none if it skipped it.
    pub(crate) fn took(&self, stage: usize) -> Option<f64> {
        self.entered
            .iter()
            .find(|(entered, _)| *entered == stage)
            .map(|(_, at)| at - self.first)
    }

    fn with(mut self, rec: &Record) -> Self {
        let start = started(rec);
        self.first = self.first.min(start);
        self.end = self.end.max(rec.at());
        self.removed = matches!(rec, Record::Removed(_));
        if let Record::Stage(mark) = rec
            && mark.stage != UNKNOWN_STAGE
            && let Some(stage) = STAGE_ORDER.iter().position(|name| *name == mark.stage)
            && self.took(stage).is_none()
        {
            self.entered.push((stage, mark.at));
        }

        self
    }
}

/// A check's record is written when it ends.
fn started(rec: &Record) -> f64 {
    if let Record::Check(check) = rec {
        check.at - check.run_ms
    } else {
        rec.at()
    }
}

/// The lives in `records`, which are in file order.
pub(crate) fn lives(records: &[&Record]) -> Vec<Life> {
    records.iter().fold(Vec::new(), |mut lives, rec| {
        let life = lives
            .pop_if(|life: &mut Life| !life.removed)
            .unwrap_or_else(|| Life::starting(started(rec)));
        lives.push(life.with(rec));
        lives
    })
}
