//! The stats pane: the review findings tables, the reasons findings were not actioned, and the idle claims.
//!
//! The model is `ob_proto::gui::Stats`, and the pane shows what it carries: counts per source, reviewer and category,
//! no time series, so there are bars (`meter`) and no sparklines.

use ob_proto::gui::{IdleWorkspace, ReasonCount, Stats, StatsRow};

/// Which findings table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// By the tool that raised the finding.
    Sources,
    /// By the reviewer persona.
    Reviewers,
    /// By category.
    Categories,
}

/// A column the table can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// The key, A to Z.
    Key,
    /// Findings.
    Findings,
    /// Findings actioned.
    Actioned,
    /// Findings not actioned.
    NotActioned,
    /// Findings not decided yet.
    Pending,
    /// Findings not actioned as noise.
    Noise,
}

/// One table row with its rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatLine<'model> {
    /// The counts.
    pub row: &'model StatsRow,
    /// Percent of decided findings that were actioned; none before any is decided.
    pub actioned_pct: Option<u8>,
    /// Percent of decided findings that were noise; none before any is decided.
    pub noise_pct: Option<u8>,
}

/// `part` of `whole` as a whole percent, rounded, at most 100; none when `whole` is zero.
#[must_use]
pub fn percent(part: u64, whole: u64) -> Option<u8> {
    let rounded = u128::from(part)
        .saturating_mul(100)
        .saturating_add(u128::from(whole).checked_div(2)?);
    let scaled = rounded.checked_div(u128::from(whole))?;

    Some(u8::try_from(scaled.min(100)).unwrap_or(100))
}

/// How many of `cells` a bar of `part` over `whole` fills, rounded, never more than `cells`.
#[must_use]
pub fn meter(part: u64, whole: u64, cells: usize) -> usize {
    percent(part, whole).map_or(0, |pct| {
        cells.saturating_mul(usize::from(pct)).saturating_add(50) / 100
    })
}

fn line(row: &StatsRow) -> StatLine<'_> {
    StatLine {
        row,
        actioned_pct: percent(row.actioned, row.decided),
        noise_pct: percent(row.noise, row.decided),
    }
}

const fn count(row: &StatsRow, column: Column) -> u64 {
    match column {
        Column::Findings => row.findings,
        Column::Actioned => row.actioned,
        Column::NotActioned => row.not_actioned,
        Column::Pending => row.pending,
        Column::Noise => row.noise,
        Column::Key => 0,
    }
}

/// A table's rows. With no `sort` they keep the server's order; a sort is stable, so equal rows keep it too.
/// `descending` puts the largest count first (and Z first for the key).
#[must_use]
pub fn table(stats: &Stats, which: Which, sort: Option<(Column, bool)>) -> Vec<StatLine<'_>> {
    let source = match which {
        Which::Sources => &stats.findings.sources,
        Which::Reviewers => &stats.findings.reviewers,
        Which::Categories => &stats.findings.categories,
    };
    let mut rows: Vec<StatLine<'_>> = source.iter().map(line).collect();
    if let Some((column, descending)) = sort {
        rows.sort_by(|left, right| {
            let order = if column == Column::Key {
                left.row.key.cmp(&right.row.key)
            } else {
                count(left.row, column).cmp(&count(right.row, column))
            };
            if descending { order.reverse() } else { order }
        });
    }

    rows
}

/// The reasons findings were not actioned, most given first, equal counts by name.
#[must_use]
pub fn reasons(stats: &Stats) -> Vec<&ReasonCount> {
    let mut rows: Vec<&ReasonCount> = stats.findings.reasons.iter().collect();
    rows.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.reason.cmp(&right.reason))
    });

    rows
}

/// The claims with no turn for `idle_days`, longest idle first.
#[must_use]
pub fn idle(stats: &Stats) -> Vec<&IdleWorkspace> {
    let mut rows: Vec<&IdleWorkspace> = stats.idle.iter().collect();
    rows.sort_by(|left, right| {
        right
            .idle_days
            .cmp(&left.idle_days)
            .then_with(|| left.ws.cmp(&right.ws))
    });

    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ob_proto::gui::FindingsStats;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn stat(key: &str, findings: u64, actioned: u64, noise: u64, decided: u64) -> StatsRow {
        StatsRow {
            key: key.to_owned(),
            findings,
            actioned,
            not_actioned: decided.saturating_sub(actioned),
            pending: findings.saturating_sub(decided),
            by_reason: BTreeMap::new(),
            overlapping: 0,
            unique: 0,
            ignored: 0,
            noise,
            decided,
            unique_actioned: 0,
        }
    }

    fn model() -> Stats {
        Stats {
            at: 0,
            idle_days: 7,
            idle: vec![
                IdleWorkspace {
                    ws: "b".to_owned(),
                    idle_days: 9,
                },
                IdleWorkspace {
                    ws: "a".to_owned(),
                    idle_days: 9,
                },
                IdleWorkspace {
                    ws: "c".to_owned(),
                    idle_days: 30,
                },
            ],
            findings: FindingsStats {
                total: 0,
                cross_source: 0,
                sources: vec![
                    stat("bot", 10, 2, 6, 8),
                    stat("panel", 4, 4, 0, 4),
                    stat("cli", 0, 0, 0, 0),
                ],
                reviewers: vec![],
                categories: vec![],
                reasons: vec![
                    ReasonCount {
                        reason: "wontfix".to_owned(),
                        count: 2,
                    },
                    ReasonCount {
                        reason: "noise".to_owned(),
                        count: 5,
                    },
                    ReasonCount {
                        reason: "dup".to_owned(),
                        count: 2,
                    },
                ],
            },
        }
    }

    #[rstest]
    #[case::none_decided(3, 0, None)]
    #[case::half(1, 2, Some(50))]
    #[case::rounds_up(2, 3, Some(67))]
    #[case::all(7, 7, Some(100))]
    #[case::capped(9, 3, Some(100))]
    fn a_rate_is_a_rounded_whole_percent(
        #[case] part: u64,
        #[case] whole: u64,
        #[case] want: Option<u8>,
    ) {
        assert_eq!(percent(part, whole), want);
    }

    #[test]
    fn a_bar_fills_its_share_of_the_cells() {
        assert_eq!(
            [
                meter(0, 10, 20),
                meter(5, 10, 20),
                meter(10, 10, 20),
                meter(1, 0, 20)
            ],
            [0, 10, 20, 0]
        );
    }

    #[test]
    fn rates_come_from_decided_findings_and_a_table_keeps_server_order_unless_sorted() {
        let stats = model();

        let unsorted: Vec<(&str, Option<u8>, Option<u8>)> = table(&stats, Which::Sources, None)
            .iter()
            .map(|row| (row.row.key.as_str(), row.actioned_pct, row.noise_pct))
            .collect();
        let by_noise: Vec<&str> = table(&stats, Which::Sources, Some((Column::Noise, true)))
            .iter()
            .map(|row| row.row.key.as_str())
            .collect();
        let by_key: Vec<&str> = table(&stats, Which::Sources, Some((Column::Key, false)))
            .iter()
            .map(|row| row.row.key.as_str())
            .collect();

        assert_eq!(
            unsorted,
            [
                ("bot", Some(25), Some(75)),
                ("panel", Some(100), Some(0)),
                ("cli", None, None)
            ]
        );
        assert_eq!(by_noise, ["bot", "panel", "cli"]);
        assert_eq!(by_key, ["bot", "cli", "panel"]);
    }

    #[test]
    fn reasons_and_idle_claims_list_the_biggest_first_with_ties_by_name() {
        let stats = model();

        let reason_names: Vec<&str> = reasons(&stats)
            .iter()
            .map(|row| row.reason.as_str())
            .collect();
        let idle_names: Vec<&str> = idle(&stats).iter().map(|row| row.ws.as_str()).collect();

        assert_eq!(reason_names, ["noise", "dup", "wontfix"]);
        assert_eq!(idle_names, ["c", "a", "b"]);
    }

    #[test]
    fn the_recorded_stats_fixture_gives_tables() {
        let text = include_str!("../../../proto/fixtures/gui/gui-stats.full.json");
        let stats: Stats = serde_json::from_str(text).expect("fixture parses");

        assert_eq!(
            table(&stats, Which::Sources, None).len(),
            stats.findings.sources.len()
        );
    }
}
