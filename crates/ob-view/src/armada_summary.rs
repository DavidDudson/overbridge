//! What one armada did, summed over its tickets from their records, open or removed.

use std::collections::BTreeMap;

use ob_fs::outcome::{CheckResult, EndStep, Outcome};
use ob_proto::gui::{
    ArmadaStatus, ArmadaSummary, ArmadaSummaryRow, ArmadaTotals, CostBreakdown, CostTotals,
    SummaryChecks, SummaryPr, SummarySteps,
};
use serde::Deserialize;

use crate::armadas::{Stored, StoredItem};

/// What is held of one ticket's workspace.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Work {
    /// Its outcome record, which outlives it.
    pub record: Option<Outcome>,
    /// The steps of a workspace that still exists; none once removed.
    pub steps: Option<Vec<EndStep>>,
    /// Tokens its history counted since the ticket started.
    pub tokens: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub armada: Stored,
    /// By workspace name.
    #[serde(default)]
    pub work: BTreeMap<String, Work>,
    /// `owner/name` of each registered repo that is on GitHub.
    #[serde(default)]
    pub slugs: BTreeMap<String, String>,
    /// The totals of those workspaces that have any.
    #[serde(default)]
    pub cost: CostBreakdown,
    /// In epoch milliseconds.
    pub now: u64,
}

fn count(found: usize) -> u32 {
    u32::try_from(found).unwrap_or(u32::MAX)
}

/// Done of the steps that were owed; none when no list was recorded.
fn steps(list: &[EndStep]) -> Option<SummarySteps> {
    let of = |state: &str| count(list.iter().filter(|step| step.state == state).count());

    (!list.is_empty()).then(|| SummarySteps {
        done: of("done"),
        total: count(list.len()).saturating_sub(of("not-needed").saturating_add(of("skipped"))),
        failed: of("failed"),
    })
}

fn checks(record: &Outcome) -> Option<SummaryChecks> {
    let held: Vec<_> = record
        .layers
        .values()
        .filter_map(|layer| layer.checks.as_ref())
        .flatten()
        .collect();

    (!held.is_empty()).then(|| SummaryChecks {
        run: held.iter().map(|check| check.runs).sum(),
        failed: count(
            held.iter()
                .filter(|check| !matches!(check.last, CheckResult::Passed))
                .count(),
        )
        .into(),
    })
}

/// A record read before the merge must not leave the merged PR open and failing.
fn settled(pr: SummaryPr, item: &StoredItem) -> SummaryPr {
    let merged = matches!(item.status, ArmadaStatus::Merged)
        && item.pr.is_none_or(|number| number == pr.number);
    if !merged {
        return pr;
    }

    SummaryPr {
        state: Some("merged".to_owned()),
        pending: SummaryPr::default().pending,
        failing: SummaryPr::default().failing,
        ..pr
    }
}

fn prs(record: Option<&Outcome>, item: &StoredItem, slug: Option<&String>) -> Vec<SummaryPr> {
    let recorded: Vec<SummaryPr> = record
        .into_iter()
        .flat_map(|record| record.layers.values())
        .filter_map(|layer| layer.pr.as_ref())
        .map(|pr| {
            let ci = pr.checks.clone().unwrap_or_default();

            SummaryPr {
                number: pr.number,
                url: pr.url.clone(),
                state: pr.state.clone(),
                review: pr.review.clone(),
                passed: ci.passed,
                pending: ci.pending,
                failing: ci.failing,
            }
        })
        .map(|pr| settled(pr, item))
        .collect();

    if !recorded.is_empty() {
        return recorded;
    }

    item.pr
        .map(|number| SummaryPr {
            number,
            url: slug.map(|slug| format!("https://github.com/{slug}/pull/{number}")),
            state: matches!(item.status, ArmadaStatus::Merged).then(|| "merged".to_owned()),
            ..SummaryPr::default()
        })
        .into_iter()
        .collect()
}

fn needs(item: &StoredItem) -> Option<String> {
    if item.landed() {
        return None;
    }
    let why = || item.why.clone().filter(|why| !why.is_empty());

    match item.status {
        ArmadaStatus::Stalled => Some(why().unwrap_or_else(|| "stalled".to_owned())),
        _ if item.held => Some(why().unwrap_or_else(|| "blocked".to_owned())),
        _ if item.waiting => Some("waiting on you".to_owned()),
        ArmadaStatus::Pending
        | ArmadaStatus::Running
        | ArmadaStatus::PrOpen
        | ArmadaStatus::Merged
        | ArmadaStatus::Dropped
        | ArmadaStatus::Unknown => None,
    }
}

fn row(item: &StoredItem, input: &Input) -> ArmadaSummaryRow {
    let work = item.workspace.as_ref().and_then(|ws| input.work.get(ws));
    let record = work.and_then(|work| work.record.as_ref());
    let live = work.and_then(|work| work.steps.as_deref());
    let ended = record.and_then(|record| record.end.as_ref());
    // a removed workspace has no live steps, so its record's ending stands
    let list = live.or_else(|| ended.map(|end| end.steps.as_slice()));
    let until = item
        .landed_at
        .or(input.armada.closed_at)
        .unwrap_or(input.now);

    ArmadaSummaryRow {
        key: item.key(),
        title: item.title.clone(),
        status: item.status,
        workspace: item.workspace.clone(),
        removed: item.workspace.is_some() && live.is_none(),
        recorded: record.is_some(),
        steps: list.and_then(steps),
        prs: prs(record, item, input.slugs.get(&item.repo)),
        checks: record.and_then(checks),
        tokens: work.and_then(|work| work.tokens),
        took_ms: item.started_at.map(|from| until.saturating_sub(from)),
        cost: item.workspace.as_ref().and_then(|ws| {
            input
                .cost
                .rows
                .iter()
                .find(|found| found.ws == *ws)
                .map(|found| found.cost)
        }),
        needs: needs(item),
    }
}

fn totals(rows: &[ArmadaSummaryRow], took_ms: Option<u64>) -> ArmadaTotals {
    let mut totals = rows.iter().fold(ArmadaTotals::default(), |mut all, row| {
        let steps = row.steps.unwrap_or_default();
        let checks = row.checks.unwrap_or_default();

        all.steps.done = all.steps.done.saturating_add(steps.done);
        all.steps.total = all.steps.total.saturating_add(steps.total);
        all.steps.failed = all.steps.failed.saturating_add(steps.failed);
        all.checks.run = all.checks.run.saturating_add(checks.run);
        all.checks.failed = all.checks.failed.saturating_add(checks.failed);
        all.prs = all.prs.saturating_add(count(row.prs.len()));
        all.prs_failing = all.prs_failing.saturating_add(count(
            row.prs.iter().filter(|pr| !pr.failing.is_empty()).count(),
        ));
        all.tokens = all.tokens.saturating_add(row.tokens.unwrap_or_default());
        all.needs = all.needs.saturating_add(u32::from(row.needs.is_some()));
        all
    });

    totals.took_ms = took_ms;
    totals
}

/// Every workspace the armada has used, abandoned attempts included.
pub(crate) fn used_workspaces(armada: &Stored) -> impl Iterator<Item = &String> {
    let held = armada
        .items
        .iter()
        .filter_map(|item| item.workspace.as_ref());

    armada.workspaces.iter().chain(held)
}

/// The armada's total, marked partial when a workspace it used recorded nothing.
fn total_cost(input: &Input) -> Option<CostTotals> {
    let rows = &input.cost.rows;
    let unrecorded =
        used_workspaces(&input.armada).any(|ws| rows.iter().all(|found| found.ws != *ws));

    (!rows.is_empty()).then_some(CostTotals {
        cost_partial: input.cost.total.cost_partial || unrecorded,
        time_partial: input.cost.total.time_partial || unrecorded,
        ..input.cost.total
    })
}

#[must_use]
pub fn summary(input: &Input) -> ArmadaSummary {
    let armada = &input.armada;
    let rows: Vec<ArmadaSummaryRow> = armada.items.iter().map(|item| row(item, input)).collect();
    let took = armada
        .created_at
        .map(|from| armada.closed_at.unwrap_or(input.now).saturating_sub(from));

    ArmadaSummary {
        name: armada.name.clone(),
        closed_at: armada.closed_at,
        totals: ArmadaTotals {
            cost: total_cost(input),
            ..totals(&rows, took)
        },
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_used_workspace_with_nothing_recorded_marks_the_total_partial() {
        let rows = serde_json::json!([{"ws": "kept", "cost": {"usd": 5.0}}]);
        for (used, partial) in [(vec!["kept"], false), (vec!["kept", "abandoned"], true)] {
            let input: Input = serde_json::from_value(serde_json::json!({
                "armada": {"name": "a", "items": [], "workspaces": used},
                "cost": {"rows": rows, "total": {"usd": 5.0}},
                "now": 0,
            }))
            .expect("input");

            let total = summary(&input).totals.cost.expect("total");

            assert_eq!((total.cost_partial, total.time_partial), (partial, partial));
        }
    }
}
