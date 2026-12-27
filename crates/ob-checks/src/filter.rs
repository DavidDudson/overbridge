use std::collections::{BTreeMap, BTreeSet};

use ob_history::filter::Criteria;
use ob_history::num::to_f64;
use ob_table::{CallFilter, FilterKind};

use crate::RecentCheck;
use crate::recent::{command_of, millis};

#[must_use]
pub fn criteria(filter: CallFilter) -> Criteria {
    Criteria {
        slower_than_ms: (filter.kind == FilterKind::Slow).then(|| to_f64(filter.slow_ms)),
        failed: filter.kind == FilterKind::Failed,
        retried: filter.kind == FilterKind::Retried,
        larger_than_chars: (filter.kind == FilterKind::Large).then(|| to_f64(filter.large_chars)),
        outcome: (filter.kind == FilterKind::Outcome).then_some(filter.outcome),
    }
}

fn run_key(row: &RecentCheck) -> String {
    format!("{}@{}@{}", row.ws, row.record.at, command_of(&row.record))
}

fn retried(rows: &[RecentCheck]) -> BTreeSet<String> {
    let mut groups: BTreeMap<&str, Vec<&RecentCheck>> = BTreeMap::new();

    // a store's answer is not a run, so it retries nothing
    for row in rows.iter().filter(|row| row.reuse.is_none()) {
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
                && (!criteria.failed || row.outcome().not_ok())
                && criteria
                    .outcome
                    .is_none_or(|outcome| row.outcome() == outcome)
                && again
                    .as_ref()
                    .is_none_or(|keys| keys.contains(&run_key(row)))
        })
        .cloned()
        .collect()
}
