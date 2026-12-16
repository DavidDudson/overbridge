//! How long a check usually runs, and when each queued check should start and finish (`src/check-estimate.ts`).
//!
//! Run times live in `<meta>/check-estimates.json`: the last [`KEPT_RUNS`] run times per repo and exact command. The
//! command in a key is the *redacted* command (`redactCommand` in `src/history.ts`); callers pass it already
//! redacted, so this crate never sees a secret and the redaction stays in one place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::ticket::{Ticket, ticket_name};

/// Recent run times (ms, oldest first) per key from [`estimate_key`].
pub type EstimateStore = BTreeMap<String, Vec<f64>>;

/// Run times kept per key: enough for a stable median, few enough to follow a repo that got faster.
pub const KEPT_RUNS: usize = 20;

/// `redactCommand` keeps at most this many characters; a command that reaches it cannot be told from another.
pub const REDACTED_MAX_CHARS: usize = 500;

/// A run's usual length: the median of `runs` past runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub run_ms: f64,
    pub runs: usize,
}

#[must_use]
pub fn estimates_file(dir: &Path) -> PathBuf {
    dir.join("check-estimates.json")
}

/// The store key of a repo's exact (redacted) command.
#[must_use]
pub fn estimate_key(repo: &str, redacted_command: &str) -> String {
    format!("cmd {repo} {redacted_command}")
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    let at = |idx: usize| sorted.get(idx).copied().unwrap_or(0.0);

    if sorted.len() % 2 == 1 {
        at(mid)
    } else {
        f64::midpoint(at(mid.saturating_sub(1)), at(mid))
    }
}

/// `store` with `run_ms` appended under the run's key.
#[must_use]
pub fn with_run(
    mut store: EstimateStore,
    repo: &str,
    redacted_command: &str,
    run_ms: f64,
) -> EstimateStore {
    let runs = store
        .entry(estimate_key(repo, redacted_command))
        .or_default();
    runs.push(run_ms);

    if runs.len() > KEPT_RUNS {
        runs.drain(..runs.len() - KEPT_RUNS);
    }

    store
}

/// The usual run time of exactly this command in `repo`; none before its first run, and for a command too long for its
/// key to tell it from another that starts the same way.
#[must_use]
pub fn estimate_for(store: &EstimateStore, repo: &str, redacted_command: &str) -> Option<Estimate> {
    if redacted_command.chars().count() >= REDACTED_MAX_CHARS {
        return None;
    }

    let runs = store.get(&estimate_key(repo, redacted_command))?;

    (!runs.is_empty()).then(|| Estimate {
        run_ms: median(runs),
        runs: runs.len(),
    })
}

/// The store in `dir`; empty when it is missing or unreadable, since estimates are only a hint. Keys with a value that
/// is not a list of non-negative numbers are dropped.
#[must_use]
pub fn read_estimates(dir: &Path) -> EstimateStore {
    let parsed = std::fs::read_to_string(estimates_file(dir))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());

    let Some(serde_json::Value::Object(map)) = parsed else {
        return EstimateStore::new();
    };

    map.into_iter()
        .filter_map(|(key, value)| {
            let runs = value
                .as_array()?
                .iter()
                .map(|num| num.as_f64().filter(|num| num.is_finite() && *num >= 0.0))
                .collect::<Option<Vec<_>>>()?;
            Some((key, runs))
        })
        .collect()
}

fn write_store(dir: &Path, store: &EstimateStore) -> std::io::Result<()> {
    let file = estimates_file(dir);
    let text = serde_json::to_string(store).map_err(std::io::Error::other)?;

    ob_fs::write_atomic(&file, format!("{text}\n").as_bytes()).map_err(Into::into)
}

/// Add a finished run. Two runs ending together can drop one sample, which an estimate can live with. Best effort.
pub fn record_run_time(dir: &Path, repo: &str, redacted_command: &str, run_ms: f64) {
    // estimates are best effort: a failed write only loses a sample
    write_store(
        dir,
        &with_run(read_estimates(dir), repo, redacted_command, run_ms),
    )
    .unwrap_or(());
}

/// Seed a missing store from past check runs, oldest first, so estimates work before the next run ends.
pub fn seed_estimates(dir: &Path, runs: &[(String, String, f64)]) {
    if estimates_file(dir).exists() {
        return;
    }

    let store = runs
        .iter()
        .fold(EstimateStore::new(), |acc, (repo, command, ms)| {
            with_run(acc, repo, command, *ms)
        });
    // estimates are best effort: a failed write only loses the seed
    write_store(dir, &store).unwrap_or(());
}

/// When a check should start and finish, as ms from now; each field is none when it cannot be known.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Eta {
    pub start_ms: Option<f64>,
    pub done_ms: Option<f64>,
    pub run_ms: Option<f64>,
}

type Lane = Option<f64>;

fn plus(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    Some(left? + right?)
}

/// Known lanes first, earliest first, so the next check takes the lane that frees first.
fn sort_lanes(mut lanes: Vec<Lane>) -> Vec<Lane> {
    lanes.sort_by(|left, right| {
        left.unwrap_or(f64::INFINITY)
            .total_cmp(&right.unwrap_or(f64::INFINITY))
    });
    lanes
}

/// The ETA of every live ticket (keyed by [`ticket_name`]) from a queue in queue order.
///
/// Runs share `slots` lanes: a
/// waiting check starts when the first lane frees up. A check with no `run_ms` has no `done_ms`, and while it holds
/// a lane no later check gets a `start_ms`, since that lane could free at any time. `redact` is `redactCommand`.
#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond timestamps fit f64 exactly"
)]
pub fn queue_etas(
    live: &[Ticket],
    store: &EstimateStore,
    slots: usize,
    now_ms: i64,
    redact: &dyn Fn(&str) -> String,
) -> BTreeMap<String, Eta> {
    let (running, waiting): (Vec<&Ticket>, Vec<&Ticket>) =
        live.iter().partition(|item| item.is_running());
    let run_of = |item: &Ticket| {
        estimate_for(store, &item.repo, &redact(&item.command)).map(|err| err.run_ms)
    };

    let running_etas: Vec<(String, Eta)> = running
        .iter()
        .copied()
        .map(|item| {
            let run_ms = run_of(item);
            let elapsed = (now_ms - item.running_since_ms.unwrap_or(now_ms)) as f64;
            (
                ticket_name(item),
                Eta {
                    start_ms: Some(0.0),
                    done_ms: run_ms.map(|res| (res - elapsed).max(0.0)),
                    run_ms,
                },
            )
        })
        .collect();

    let free = slots.saturating_sub(running.len());
    let mut lanes = sort_lanes(
        running_etas
            .iter()
            .map(|(_, err)| err.done_ms)
            .chain(std::iter::repeat_n(Some(0.0), free))
            .collect(),
    );
    let mut etas = running_etas;

    for item in waiting {
        let first = if lanes.is_empty() {
            None
        } else {
            Some(lanes.remove(0))
        };
        let start_ms = if lanes.contains(&None) || first == Some(None) {
            None
        } else {
            Some(first.flatten().unwrap_or(0.0))
        };
        let run_ms = run_of(item);
        let done_ms = plus(start_ms, run_ms);

        etas.push((
            ticket_name(item),
            Eta {
                start_ms,
                done_ms,
                run_ms,
            },
        ));
        lanes.push(done_ms);
        lanes = sort_lanes(lanes);
    }

    etas.into_iter().collect()
}

/// How many checks run at once in the estimate: what runs now, at least one, at most `max_parallel`.
#[must_use]
pub fn eta_slots(running_count: usize, max_parallel: Option<usize>) -> usize {
    max_parallel.unwrap_or(usize::MAX).min(running_count.max(1))
}

/// When the last of `done_ms_list` finishes, or none when any of them is unknown.
#[must_use]
pub fn last_done_ms(done_ms_list: &[Option<f64>]) -> Option<f64> {
    done_ms_list
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map(|all| all.into_iter().fold(0.0, f64::max))
}

/// `; estimated start in ~2m, run ~3m10s`, with each part only when it is known, or empty when neither is.
#[must_use]
pub fn eta_summary(eta: Option<&Eta>) -> String {
    let parts: Vec<String> = eta
        .into_iter()
        .flat_map(|err| {
            [
                err.start_ms
                    .map(|ms| format!("estimated start in ~{}", format_duration(ms))),
                err.run_ms.map(|ms| format!("run ~{}", format_duration(ms))),
            ]
        })
        .flatten()
        .collect();

    if parts.is_empty() {
        String::new()
    } else {
        format!("; {}", parts.join(", "))
    }
}

/// A duration as `42s`, `3m05s` or `2h07m`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "rounded and clamped to a non-negative whole number of seconds first"
)]
#[must_use]
pub fn format_duration(ms: f64) -> String {
    let secs = (ms / 1000.0).round().max(0.0) as u64;

    if secs < 60 {
        return format!("{secs}s");
    }

    let mins = secs / 60;

    if mins < 60 {
        format!("{mins}m{:02}s", secs % 60)
    } else {
        format!("{}h{:02}m", mins / 60, mins % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn store(runs: &[f64]) -> EstimateStore {
        EstimateStore::from([("cmd r build".to_owned(), runs.to_vec())])
    }

    fn ticket(pid: i64, command: &str, running_since: Option<i64>) -> Ticket {
        Ticket {
            pid,
            ws: "w".to_owned(),
            repo: "r".to_owned(),
            command: command.to_owned(),
            queued_at_ms: pid,
            priority: None,
            rank: Some(0),
            icon: None,
            heavy: None,
            run_pid: running_since.map(|_| pid),
            running_since_ms: running_since,
            hold: None,
        }
    }

    fn etas(
        running: &[Ticket],
        waiting: &[Ticket],
        store: &EstimateStore,
        slots: usize,
        now: i64,
    ) -> Vec<(i64, Eta)> {
        let live: Vec<Ticket> = running.iter().chain(waiting).cloned().collect();
        let by_name = queue_etas(&live, store, slots, now, &|ch| ch.to_owned());
        running
            .iter()
            .chain(waiting)
            .map(|item| {
                (
                    item.pid,
                    by_name.get(&ticket_name(item)).copied().unwrap_or_default(),
                )
            })
            .collect()
    }

    #[rstest]
    #[case::odd(&[3.0, 1.0, 2.0], 2.0)]
    #[case::even(&[4.0, 1.0, 3.0, 2.0], 2.5)]
    #[case::one(&[7.0], 7.0)]
    fn median_of_runs(#[case] runs: &[f64], #[case] expected: f64) {
        assert_eq!(
            estimate_for(&store(runs), "r", "build"),
            Some(Estimate {
                run_ms: expected,
                runs: runs.len()
            })
        );
    }

    #[test]
    fn no_estimate_before_a_run_or_for_a_long_command() {
        assert_eq!(estimate_for(&store(&[]), "r", "build"), None);
        assert_eq!(estimate_for(&store(&[1.0]), "r", "other"), None);
        let long = "x".repeat(REDACTED_MAX_CHARS);
        let string = EstimateStore::from([(estimate_key("r", &long), vec![1.0])]);
        assert_eq!(estimate_for(&string, "r", &long), None);
    }

    #[test]
    fn keeps_the_last_twenty_runs() {
        let string = (1..=25).fold(EstimateStore::new(), |acc, idx| {
            with_run(acc, "r", "build", f64::from(idx))
        });
        let runs = string.get("cmd r build").cloned().unwrap_or_default();
        assert_eq!(
            (runs.len(), runs.first().copied(), runs.last().copied()),
            (20, Some(6.0), Some(25.0))
        );
    }

    #[test]
    fn store_round_trips_and_drops_bad_entries() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            estimates_file(dir.path()),
            r#"{"cmd r build":[1000,2000],"bad":[-1],"worse":"x"}"#,
        )
        .unwrap();
        assert_eq!(read_estimates(dir.path()), store(&[1000.0, 2000.0]));

        record_run_time(dir.path(), "r", "build", 3000.0);
        assert_eq!(read_estimates(dir.path()), store(&[1000.0, 2000.0, 3000.0]));
    }

    #[test]
    fn a_missing_or_torn_store_is_empty_and_seeding_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_estimates(dir.path()), EstimateStore::new());

        seed_estimates(
            dir.path(),
            &[
                ("r".to_owned(), "build".to_owned(), 5.0),
                ("r".to_owned(), "build".to_owned(), 7.0),
            ],
        );
        assert_eq!(read_estimates(dir.path()), store(&[5.0, 7.0]));

        seed_estimates(dir.path(), &[("r".to_owned(), "build".to_owned(), 99.0)]);
        assert_eq!(read_estimates(dir.path()), store(&[5.0, 7.0]));
    }

    #[test]
    fn waiting_checks_take_the_first_free_lane() {
        let string = store(&[10_000.0]);
        let run = [ticket(1, "build", Some(0))];
        let wait = [ticket(2, "build", None), ticket(3, "build", None)];

        let one_lane = etas(&run, &wait, &string, 1, 4_000);
        assert_eq!(
            one_lane.first().map(|err| err.1),
            Some(Eta {
                start_ms: Some(0.0),
                done_ms: Some(6_000.0),
                run_ms: Some(10_000.0)
            })
        );
        assert_eq!(
            one_lane.get(1).map(|err| err.1),
            Some(Eta {
                start_ms: Some(6_000.0),
                done_ms: Some(16_000.0),
                run_ms: Some(10_000.0)
            })
        );
        assert_eq!(
            one_lane.get(2).map(|err| err.1),
            Some(Eta {
                start_ms: Some(16_000.0),
                done_ms: Some(26_000.0),
                run_ms: Some(10_000.0)
            })
        );

        let two_lanes = etas(&run, &wait, &string, 2, 4_000);
        assert_eq!(two_lanes.get(1).and_then(|err| err.1.start_ms), Some(0.0));
        assert_eq!(
            two_lanes.get(2).and_then(|err| err.1.start_ms),
            Some(6_000.0)
        );
    }

    #[test]
    fn an_unknown_run_blocks_every_later_start() {
        let string = store(&[10_000.0]);
        let run = [ticket(1, "unknown", Some(0))];
        let wait = [ticket(2, "build", None)];
        let err = etas(&run, &wait, &string, 1, 1_000);

        assert_eq!(
            err.first().map(|err| err.1),
            Some(Eta {
                start_ms: Some(0.0),
                done_ms: None,
                run_ms: None
            })
        );
        assert_eq!(
            err.get(1).map(|err| err.1),
            Some(Eta {
                start_ms: None,
                done_ms: None,
                run_ms: Some(10_000.0)
            })
        );
    }

    #[rstest]
    #[case(0.0, "0s")]
    #[case(41_600.0, "42s")]
    #[case(185_000.0, "3m05s")]
    #[case(7_620_000.0, "2h07m")]
    #[case(-5.0, "0s")]
    fn durations(#[case] ms: f64, #[case] expected: &str) {
        assert_eq!(format_duration(ms), expected);
    }

    #[test]
    fn summaries_name_only_what_is_known() {
        let both = Eta {
            start_ms: Some(120_000.0),
            done_ms: None,
            run_ms: Some(190_000.0),
        };
        assert_eq!(
            eta_summary(Some(&both)),
            "; estimated start in ~2m00s, run ~3m10s"
        );
        assert_eq!(
            eta_summary(Some(&Eta {
                run_ms: Some(5_000.0),
                ..Eta::default()
            })),
            "; run ~5s"
        );
        assert_eq!(eta_summary(Some(&Eta::default())), "");
        assert_eq!(eta_summary(None), "");
    }

    #[test]
    fn slots_and_last_done() {
        assert_eq!(
            (
                eta_slots(0, Some(4)),
                eta_slots(3, Some(2)),
                eta_slots(3, None)
            ),
            (1, 2, 3)
        );
        assert_eq!(last_done_ms(&[Some(5.0), Some(9.0)]), Some(9.0));
        assert_eq!(last_done_ms(&[Some(5.0), None]), None);
    }
}
