//! How many workspaces this machine runs well, per repo, learned from the check history.
//!
//! Half-hour windows are grouped by how many workspaces ran checks in them. A repo's wait in a group is what its checks
//! queued, over the checks that ran. The ideal and the max are the last workspace counts before that wait passes a bound.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::num::{num, to_f64, to_i64};
use crate::record::{Check, Record};
use crate::store;

/// The snapshot's file name under the meta folder. `ob-guard` reads it.
const SNAPSHOT: &str = "capacity.json";
pub(crate) const HISTORY_MS: f64 = 7.0 * 86_400_000.0;
const WINDOW_MS: f64 = 1_800_000.0;
const IDEAL_WAIT_MS: f64 = 10_000.0;
const MAX_WAIT_MS: f64 = 30_000.0;
/// The limit while the history says nothing.
const COLD_START: usize = 8;
/// Neighbouring workspace counts are pooled until they hold this many windows.
const POOL_WINDOWS: usize = 3;
/// The exit of a check that gave up waiting.
const GAVE_UP: f64 = 75.0;

#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    windows: usize,
    queued_ms: f64,
    done: usize,
}

impl Tally {
    fn plus(self, other: Self) -> Self {
        Self {
            windows: self.windows.saturating_add(other.windows),
            queued_ms: self.queued_ms + other.queued_ms,
            done: self.done.saturating_add(other.done),
        }
    }

    /// Wait per check that ran; endless when every check gave up.
    fn wait_ms(self) -> f64 {
        if self.done == 0 {
            if self.queued_ms > 0.0 {
                f64::INFINITY
            } else {
                0.0
            }
        } else {
            self.queued_ms / to_f64(self.done)
        }
    }
}

/// Workspace counts pooled: the highest count in the pool and what its windows add up to.
type Pool = (usize, Tally);

fn pools(by_count: &BTreeMap<usize, Tally>) -> Vec<Pool> {
    let (mut full, rest) = by_count.iter().fold(
        (Vec::new(), None::<Pool>),
        |(mut full, open), (count, tally)| {
            let grown = (*count, open.map_or(*tally, |(_, held)| held.plus(*tally)));

            if grown.1.windows >= POOL_WINDOWS {
                full.push(grown);
                (full, None)
            } else {
                (full, Some(grown))
            }
        },
    );

    // a thin tail says too little on its own, so it joins the pool below it
    if let Some((count, tally)) = rest {
        let below = full.pop().map_or_else(Tally::default, |(_, held)| held);

        full.push((count, below.plus(tally)));
    }

    full.into_iter().fold(Vec::new(), steady)
}

/// A slow pool under a faster, busier one is noise, so the two count as one and the wait only ever rises with the count.
fn steady(mut pools: Vec<Pool>, mut next: Pool) -> Vec<Pool> {
    while let Some((_, below)) = pools.pop_if(|(_, below)| below.wait_ms() > next.1.wait_ms()) {
        next.1 = below.plus(next.1);
    }
    pools.push(next);
    pools
}

/// The last count before the wait reaches `bound_ms`. A bound never reached, or one pool alone, which shows no rise
/// with the count, does not lower the limit below the cold start.
fn ceiling(pools: &[Pool], bound_ms: f64) -> usize {
    let good = pools
        .iter()
        .take_while(|(_, tally)| tally.wait_ms() < bound_ms)
        .count();
    let last = good
        .checked_sub(1)
        .and_then(|at| pools.get(at))
        .map(|(count, _)| *count);

    if good < pools.len() && pools.len() > 1 {
        last.unwrap_or(1)
    } else {
        last.unwrap_or(COLD_START).max(COLD_START)
    }
}

/// One repo's limits, and the pooled figures behind them.
#[derive(Debug)]
struct Limits {
    ideal: usize,
    max: usize,
    windows: usize,
    pools: Vec<Pool>,
}

impl Limits {
    fn of(by_count: &BTreeMap<usize, Tally>) -> Self {
        let windows: usize = by_count.values().map(|tally| tally.windows).sum();

        if windows < POOL_WINDOWS {
            return Self {
                ideal: COLD_START,
                max: COLD_START,
                windows,
                pools: Vec::new(),
            };
        }
        let pools = pools(by_count);

        Self {
            ideal: ceiling(&pools, IDEAL_WAIT_MS),
            max: ceiling(&pools, MAX_WAIT_MS),
            windows,
            pools,
        }
    }

    fn to_json(&self) -> Value {
        let rows: Vec<Value> = self
            .pools
            .iter()
            .map(|(count, tally)| {
                json!({
                    "workspaces": count,
                    "windows": tally.windows,
                    "waitMs": num(tally.wait_ms().round()),
                })
            })
            .collect();

        json!({
            "ideal": self.ideal,
            "max": self.max,
            "windows": self.windows,
            "measured": !self.pools.is_empty(),
            "rows": rows,
        })
    }
}

#[derive(Default)]
struct Window<'a> {
    workspaces: BTreeSet<&'a str>,
    repos: BTreeMap<&'a str, Tally>,
}

/// How far apart two records of one wait may say it started.
const SAME_WAIT_MS: f64 = 5_000.0;

const fn as_check(record: &Record) -> Option<&Check> {
    if let Record::Check(check) = record {
        Some(check)
    } else {
        None
    }
}

/// The gave-up records whose wait a detached holder went on to record again, from the same start.
fn resumed(all: &[(String, Vec<Record>)]) -> BTreeSet<*const Check> {
    let since = |check: &Check| check.at - check.run_ms - check.queued_ms;
    let gave_up = |check: &Check| (check.exit - GAVE_UP).abs() <= f64::EPSILON;

    all.iter()
        .flat_map(|(_, records)| {
            let (left, ran): (Vec<&Check>, Vec<&Check>) = records
                .iter()
                .filter_map(as_check)
                .partition(|check| gave_up(check));

            left.into_iter().filter(move |first| {
                ran.iter().any(|later| {
                    later.command == first.command
                        && later.at >= first.at
                        && (since(later) - since(first)).abs() <= SAME_WAIT_MS
                })
            })
        })
        .map(std::ptr::from_ref)
        .collect()
}

/// Every repo's limits over the last 7 days of `all`.
#[must_use]
pub fn compute(all: &[(String, Vec<Record>)], now: f64) -> Value {
    let resumed = resumed(all);
    let checks = all.iter().flat_map(|(ws, records)| {
        records.iter().filter_map(move |record| match record {
            Record::Check(check) if check.at >= now - HISTORY_MS => Some((ws.as_str(), check)),
            Record::Claude(_)
            | Record::Check(_)
            | Record::CheckReuse(_)
            | Record::Usage(_)
            | Record::Context(_)
            | Record::Subagent(_)
            | Record::Review(_)
            | Record::ReviewOutcome(_)
            | Record::Stage(_)
            | Record::Removed(_)
            | Record::Tasks(_)
            | Record::Turn(_)
            | Record::Reclaim(_)
            | Record::Denial(_)
            | Record::Audit(_)
            | Record::Request(_)
            | Record::Hook(_)
            | Record::Job(_)
            | Record::EngineError(_)
            | Record::UsageSample(_)
            | Record::MachineSample(_)
            | Record::Spawns(_)
            | Record::LimitSample(_) => None,
        })
    });
    let windows = checks.fold(
        BTreeMap::<i64, Window<'_>>::new(),
        |mut windows, (ws, check)| {
            let window = windows
                .entry(to_i64((check.at / WINDOW_MS).floor()))
                .or_default();
            let tally = window.repos.entry(check.repo.as_str()).or_default();

            window.workspaces.insert(ws);
            if !resumed.contains(&std::ptr::from_ref(check)) {
                tally.queued_ms += check.queued_ms;
            }
            tally.done = tally
                .done
                .saturating_add(usize::from((check.exit - GAVE_UP).abs() > f64::EPSILON));
            windows
        },
    );
    let mut repos = BTreeMap::<&str, BTreeMap<usize, Tally>>::new();

    for window in windows.values() {
        for (repo, tally) in &window.repos {
            let seen = repos
                .entry(repo)
                .or_default()
                .entry(window.workspaces.len())
                .or_default();

            *seen = seen.plus(Tally {
                windows: 1,
                ..*tally
            });
        }
    }
    let repos: Map<String, Value> = repos
        .iter()
        .map(|(repo, by_count)| ((*repo).to_owned(), Limits::of(by_count).to_json()))
        .collect();

    json!({ "at": num(now), "repos": repos })
}

/// How old a snapshot may be before a start reads the history again.
const FRESH_MS: f64 = 3_600_000.0;

/// Reads the history again when the snapshot is over an hour old. A week with no check empties the snapshot.
///
/// # Errors
/// The meta folder cannot be written.
pub fn refresh(meta: &Path, now: f64) -> Result<(), ob_fs::FsError> {
    let saved = std::fs::read_to_string(meta.join(SNAPSHOT))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|report| report.get("at")?.as_f64());

    if saved.is_some_and(|at| now - at < FRESH_MS) {
        return Ok(());
    }
    let history = meta.join("history");
    let all: Vec<(String, Vec<Record>)> = store::workspaces(&history)
        .into_iter()
        .map(|ws| {
            let records = store::read_records(&history, &ws, now - HISTORY_MS);

            (ws, records)
        })
        .collect();

    save(meta, &compute(&all, now))
}

/// Writes the snapshot that starting a workspace reads.
///
/// # Errors
/// The meta folder cannot be written.
pub fn save(meta: &Path, report: &Value) -> Result<(), ob_fs::FsError> {
    ob_fs::write_json(&meta.join(SNAPSHOT), report)
}

/// The report as text, one block per repo.
#[must_use]
pub(crate) fn lines(report: &Value) -> Vec<String> {
    let repos = report.get("repos").and_then(Value::as_object);

    repos
        .into_iter()
        .flatten()
        .flat_map(|(repo, limits)| {
            let measured = limits.get("measured") == Some(&Value::Bool(true));
            let head = format!(
                "{repo}: ideal {}, max {} ({} half-hour windows{})",
                limits["ideal"],
                limits["max"],
                limits["windows"],
                if measured { "" } else { ", too few to measure" },
            );
            let rows = limits.get("rows").and_then(Value::as_array);
            let rows = rows.into_iter().flatten().map(|row| {
                let wait = row["waitMs"].as_f64().map_or_else(
                    || "every check gave up".to_owned(),
                    |ms| format!("wait {}", crate::report::duration(ms)),
                );

                format!(
                    "  up to {} workspace(s): {wait} ({} windows)",
                    row["workspaces"], row["windows"]
                )
            });

            std::iter::once(head).chain(rows)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{compute, lines};
    use crate::record::Record;

    const NOW: f64 = 1_000.0 * 1_800_000.0;

    fn check(at: f64, repo: &str, queued_s: u32, exit: u32) -> Record {
        serde_json::from_value(json!({
            "kind": "check", "at": at, "repo": repo, "command": "cargo test", "cls": "test",
            "queuedMs": queued_s.saturating_mul(1000), "runMs": 1, "exit": exit,
        }))
        .unwrap()
    }

    /// Three windows for each `(workspaces, wait in seconds)`, every workspace running one check per window.
    fn history(levels: &[(u32, u32)]) -> Vec<(String, Vec<Record>)> {
        let ran = levels
            .iter()
            .flat_map(|level| [*level; 3])
            .zip(1_u32..)
            .flat_map(|((workspaces, wait), back)| {
                let at = f64::from(back).mul_add(-1_800_000.0, NOW);

                (0..workspaces).map(move |ws| (format!("w{ws}"), check(at, "app", wait, 0)))
            });
        let mut all = std::collections::BTreeMap::<String, Vec<Record>>::new();

        for (ws, record) in ran {
            all.entry(ws).or_default().push(record);
        }

        all.into_iter().collect()
    }

    #[rstest]
    #[case::the_baseline_of_2751(&[(2, 0), (4, 0), (6, 1), (8, 5), (10, 7), (13, 20), (17, 71), (24, 98)], 10, 13)]
    #[case::never_slow_keeps_the_highest_count_seen(&[(9, 0), (15, 2)], 15, 15)]
    #[case::little_load_does_not_lower_the_cold_start(&[(1, 0), (3, 0)], 8, 8)]
    #[case::a_slow_count_under_fast_busier_ones_is_noise(&[(1, 40), (8, 0)], 8, 8)]
    #[case::one_slow_pool_shows_no_rise(&[(17, 33)], 8, 8)]
    #[case::slow_from_the_first_count(&[(2, 45), (3, 60)], 1, 1)]
    fn limits_are_the_last_counts_under_the_wait_bounds(
        #[case] levels: &[(u32, u32)],
        #[case] ideal: u32,
        #[case] max: u32,
    ) {
        let got = compute(&history(levels), NOW);

        assert_eq!(
            (&got["repos"]["app"]["ideal"], &got["repos"]["app"]["max"]),
            (&json!(ideal), &json!(max))
        );
    }

    #[test]
    fn another_repo_adds_to_the_load_but_not_to_the_wait() {
        let at = |back: u32| f64::from(back).mul_add(-1_800_000.0, NOW);
        let all: Vec<(String, Vec<Record>)> = vec![
            (
                "a".to_owned(),
                (1..=3).map(|back| check(at(back), "app", 40, 0)).collect(),
            ),
            (
                "b".to_owned(),
                (1..=3).map(|back| check(at(back), "lib", 0, 0)).collect(),
            ),
        ];

        assert_eq!(
            lines(&compute(&all, NOW)),
            [
                "app: ideal 8, max 8 (3 half-hour windows)",
                "  up to 2 workspace(s): wait 40s (3 windows)",
                "lib: ideal 8, max 8 (3 half-hour windows)",
                "  up to 2 workspace(s): wait 0ms (3 windows)",
            ]
        );
    }

    #[test]
    fn a_check_that_gave_up_counts_its_wait_and_old_checks_count_nothing() {
        let at = |back: u32| f64::from(back).mul_add(-1_800_000.0, NOW);
        let mut records: Vec<Record> = (1..=3).map(|back| check(at(back), "app", 6, 0)).collect();

        records.push(check(at(1), "app", 30, 75));
        records.push(check(8.0_f64.mul_add(-86_400_000.0, NOW), "old", 90, 0));
        let got = compute(&[("a".to_owned(), records)], NOW);

        assert_eq!(got["repos"]["app"]["rows"][0]["waitMs"], json!(16_000));
        assert_eq!(got["repos"].get("old"), None);
    }

    #[test]
    fn a_wait_a_detached_holder_recorded_again_counts_once() {
        let at = |back: u32| f64::from(back).mul_add(-1_800_000.0, NOW);
        let mut records: Vec<Record> = (1..=3).map(|back| check(at(back), "app", 6, 0)).collect();

        records.push(check(at(1) - 4_000.0, "app", 2, 75));
        let got = compute(&[("a".to_owned(), records)], NOW);

        assert_eq!(got["repos"]["app"]["rows"][0]["waitMs"], json!(6_000));
    }

    #[test]
    fn two_windows_are_too_few_to_measure() {
        let all = vec![(
            "a".to_owned(),
            vec![
                check(NOW - 1.0, "app", 90, 0),
                check(NOW - 1_800_001.0, "app", 90, 0),
            ],
        )];

        assert_eq!(
            lines(&compute(&all, NOW)),
            ["app: ideal 8, max 8 (2 half-hour windows, too few to measure)"]
        );
    }
}
