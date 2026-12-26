use std::collections::{BTreeMap, BTreeSet};

use ob_checkq::estimate::format_duration;
use ob_history::filter::Criteria;
use ob_history::num::to_f64;

use crate::RecentCheck;
use crate::recent::{command_of, millis, passed};

const SLOW_STEPS: [u64; 4] = [10_000, 30_000, 60_000, 300_000];
const LARGE_STEPS: [u64; 3] = [10_000, 50_000, 200_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    All,
    Slow,
    Failed,
    Retried,
    Large,
}

pub const CALL_KINDS: &[FilterKind] = &[
    FilterKind::All,
    FilterKind::Slow,
    FilterKind::Failed,
    FilterKind::Retried,
    FilterKind::Large,
];

pub const CHECK_KINDS: &[FilterKind] = &[
    FilterKind::All,
    FilterKind::Slow,
    FilterKind::Failed,
    FilterKind::Retried,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallFilter {
    pub kind: FilterKind,
    pub slow_ms: u64,
    pub large_chars: u64,
}

impl Default for CallFilter {
    fn default() -> Self {
        Self {
            kind: FilterKind::All,
            slow_ms: 60_000,
            large_chars: 50_000,
        }
    }
}

fn step_after(steps: &[u64], value: u64) -> u64 {
    steps
        .iter()
        .copied()
        .find(|step| *step > value)
        .or_else(|| steps.first().copied())
        .unwrap_or(value)
}

impl CallFilter {
    #[must_use]
    pub fn next_kind(self, kinds: &[FilterKind]) -> Self {
        let next = kinds
            .iter()
            .position(|kind| *kind == self.kind)
            .map_or(0, |at| at.saturating_add(1));
        let kind = kinds
            .get(next)
            .or_else(|| kinds.first())
            .copied()
            .unwrap_or(FilterKind::All);

        Self { kind, ..self }
    }

    #[must_use]
    pub fn next_threshold(self) -> Option<Self> {
        match self.kind {
            FilterKind::Slow => Some(Self {
                slow_ms: step_after(&SLOW_STEPS, self.slow_ms),
                ..self
            }),
            FilterKind::Large => Some(Self {
                large_chars: step_after(&LARGE_STEPS, self.large_chars),
                ..self
            }),
            FilterKind::All | FilterKind::Failed | FilterKind::Retried => None,
        }
    }

    #[must_use]
    pub fn note(self) -> String {
        match self.kind {
            FilterKind::All => String::new(),
            FilterKind::Slow => format!("slow > {}", format_duration(self.slow_ms)),
            FilterKind::Failed => "failed".to_owned(),
            FilterKind::Retried => "retried".to_owned(),
            FilterKind::Large => format!(
                "output > {}k chars",
                self.large_chars.saturating_add(500) / 1000
            ),
        }
    }

    #[must_use]
    pub fn criteria(self) -> Criteria {
        Criteria {
            slower_than_ms: (self.kind == FilterKind::Slow).then(|| to_f64(self.slow_ms)),
            failed: self.kind == FilterKind::Failed,
            retried: self.kind == FilterKind::Retried,
            larger_than_chars: (self.kind == FilterKind::Large).then(|| to_f64(self.large_chars)),
        }
    }
}

fn run_key(row: &RecentCheck) -> String {
    format!("{}@{}@{}", row.ws, row.record.at, command_of(&row.record))
}

fn retried(rows: &[RecentCheck]) -> BTreeSet<String> {
    let mut groups: BTreeMap<&str, Vec<&RecentCheck>> = BTreeMap::new();

    for row in rows {
        groups.entry(row.ws.as_str()).or_default().push(row);
    }
    let start = |row: &RecentCheck| row.record.at.saturating_sub(millis(&row.record.run_ms));
    let kind = |row: &RecentCheck| (row.record.repo.clone(), command_of(&row.record).to_owned());
    let mut out = BTreeSet::new();

    for mut list in groups.into_values() {
        list.sort_by_key(|row| start(row));

        for (at, row) in list.iter().enumerate() {
            let next = list
                .iter()
                .skip(at.saturating_add(1))
                .find(|later| start(later) >= row.record.at);

            if next.is_some_and(|later| kind(later) == kind(row)) {
                out.insert(run_key(row));
            }
        }
    }

    out
}

#[must_use]
pub fn filter_checks(rows: &[RecentCheck], criteria: &Criteria) -> Vec<RecentCheck> {
    if criteria.larger_than_chars.is_some() {
        return Vec::new();
    }
    let again = criteria.retried.then(|| retried(rows));

    rows.iter()
        .filter(|row| {
            criteria
                .slower_than_ms
                .is_none_or(|ms| to_f64(millis(&row.record.run_ms)) > ms)
                && (!criteria.failed || !passed(&row.record))
                && again
                    .as_ref()
                    .is_none_or(|keys| keys.contains(&run_key(row)))
        })
        .cloned()
        .collect()
}
