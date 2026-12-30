//! How long each workspace took to first enter each lifecycle stage, and how long it spent in each.

use crate::record::Record;
use crate::stages::{MERGED, STAGE_ORDER, UNKNOWN_STAGE};

/// One workspace under its name: a `removed` record ends it, and later records start another.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Life {
    /// Its removal, else its newest record.
    end: f64,
    removed: bool,
    first: f64,
    /// The first entry into each stage, by its place in `STAGE_ORDER`.
    entered: Vec<(usize, f64)>,
    /// The time of each stage it has left, one entry a span.
    spent: Vec<(usize, f64)>,
    /// The stage it is in and since when; none before the first, in an unknown one and once merged.
    open: Option<(usize, f64)>,
}

impl Life {
    const fn starting(at: f64) -> Self {
        Self {
            end: at,
            removed: false,
            first: at,
            entered: Vec::new(),
            spent: Vec::new(),
            open: None,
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

    /// The milliseconds it spent in the stage, a stage still open at its end counted up to it.
    pub(crate) fn spent(&self, stage: usize) -> f64 {
        let open = self
            .open
            .map(|(open, since)| (open, (self.end - since).max(0.0)));

        self.spent
            .iter()
            .copied()
            .chain(open)
            .filter(|(spent, _)| *spent == stage)
            .fold(0.0, |sum, (_, ms)| sum + ms)
    }

    /// Records its first entry into the stage.
    fn enter(&mut self, stage: usize, at: f64) {
        if self.took(stage).is_none() {
            self.entered.push((stage, at));
        }
    }

    fn with(mut self, rec: &Record) -> Self {
        let start = started(rec);
        self.first = self.first.min(start);
        self.end = self.end.max(rec.at());
        self.removed = matches!(rec, Record::Removed(_));
        if let Record::Stage(mark) = rec {
            let stage = STAGE_ORDER
                .iter()
                .position(|name| *name == mark.stage)
                .filter(|_| mark.stage != UNKNOWN_STAGE);
            if let Some((left, since)) = self.open.take() {
                self.spent.push((left, (mark.at - since).max(0.0)));
            }
            if let Some(stage) = stage {
                self.enter(stage, mark.at);
                self.open = (mark.stage != MERGED).then_some((stage, mark.at));
            }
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
