//! How long a check usually runs, and when each queued check should start and finish.
//!
//! Run times live in `<meta>/check-estimates.json`: the last `history.kept-runs` run times per repo
//! and exact command. The command in a key is the *redacted* command; callers pass it already
//! redacted, so this crate never sees a secret and the redaction stays in one place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::predict::{Prediction, Predictor};
use crate::ticket::{Ticket, file_name};

/// Recent run times (ms, oldest first) per key from [`store_key`].
pub type Store = BTreeMap<String, Vec<u64>>;

/// The most characters a redacted command keeps; a command that reaches it cannot be told from another.
pub const REDACTED_MAX_CHARS: usize = 500;

/// A run's usual length: the median of `runs` past runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub run_ms: u64,
    pub runs: usize,
    pub max_ms: u64,
}

#[must_use]
pub fn estimates_file(dir: &Path) -> PathBuf {
    dir.join("check-estimates.json")
}

/// The store key of a repo's exact (redacted) command.
#[must_use]
pub fn store_key(repo: &str, redacted_command: &str) -> String {
    format!("cmd {repo} {redacted_command}")
}

pub(crate) fn median(values: &[u64]) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    let at = |idx: usize| sorted.get(idx).copied().unwrap_or(0);

    if sorted.len() % 2 == 1 {
        at(mid)
    } else {
        at(mid.saturating_sub(1)).midpoint(at(mid))
    }
}

/// `store` with `run_ms` appended under the run's key.
#[must_use]
pub fn with_run(
    mut store: Store,
    repo: &str,
    redacted_command: &str,
    run_ms: u64,
    kept: usize,
) -> Store {
    let runs = store.entry(store_key(repo, redacted_command)).or_default();
    runs.push(run_ms);

    if runs.len() > kept {
        runs.drain(..runs.len().saturating_sub(kept));
    }

    store
}

#[must_use]
pub fn peaks_file(dir: &Path) -> PathBuf {
    dir.join("check-peaks.json")
}

// The highest kept peak, not the median: the memory floor has to hold on the worst run.
#[must_use]
pub fn peak_for(store: &Store, repo: &str, redacted_command: &str) -> Option<u64> {
    if redacted_command.chars().count() >= REDACTED_MAX_CHARS {
        return None;
    }

    store
        .get(&store_key(repo, redacted_command))?
        .iter()
        .copied()
        .max()
}

#[must_use]
pub fn read_peaks(dir: &Path) -> Store {
    read_store(&peaks_file(dir))
}

pub fn record_peak(dir: &Path, repo: &str, redacted_command: &str, bytes: u64, kept: usize) {
    write_store(
        &peaks_file(dir),
        &with_run(read_peaks(dir), repo, redacted_command, bytes, kept),
    )
    .unwrap_or(());
}

/// The usual run time of exactly this command in `repo`; none before its first run, and for a
/// command too long for its key to tell it from another that starts the same way.
#[must_use]
pub fn recorded_for(store: &Store, repo: &str, redacted_command: &str) -> Option<Estimate> {
    if redacted_command.chars().count() >= REDACTED_MAX_CHARS {
        return None;
    }

    let runs = store.get(&store_key(repo, redacted_command))?;

    (!runs.is_empty()).then(|| Estimate {
        run_ms: median(runs),
        runs: runs.len(),
        max_ms: runs.iter().copied().max().unwrap_or(0),
    })
}

/// The store in `dir`; empty when it is missing or unreadable, since estimates are only a hint.
/// Keys with a value that is not a list of whole non-negative numbers are dropped.
#[must_use]
pub fn read_estimates(dir: &Path) -> Store {
    read_store(&estimates_file(dir))
}

fn read_store(file: &Path) -> Store {
    let parsed = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());

    let Some(serde_json::Value::Object(map)) = parsed else {
        return Store::new();
    };

    map.into_iter()
        .filter_map(|(key, value)| {
            let runs = value
                .as_array()?
                .iter()
                .map(serde_json::Value::as_u64)
                .collect::<Option<Vec<_>>>()?;
            Some((key, runs))
        })
        .collect()
}

fn write_store(file: &Path, store: &Store) -> std::io::Result<()> {
    let text = serde_json::to_string(store).map_err(std::io::Error::other)?;

    ob_fs::write_atomic(file, format!("{text}\n").as_bytes()).map_err(Into::into)
}

/// Add a finished run. Two runs ending together can drop one sample, which an estimate can live with. Best effort.
pub fn record_run_time(dir: &Path, repo: &str, redacted_command: &str, run_ms: u64, kept: usize) {
    // estimates are best effort: a failed write only loses a sample
    write_store(
        &estimates_file(dir),
        &with_run(read_estimates(dir), repo, redacted_command, run_ms, kept),
    )
    .unwrap_or(());
}

/// Seed a missing store from past check runs, oldest first, so estimates work before the next run ends.
pub fn seed_estimates(dir: &Path, runs: &[(String, String, u64)], kept: usize) {
    if estimates_file(dir).exists() {
        return;
    }

    let store = runs.iter().fold(Store::new(), |acc, (repo, command, ms)| {
        with_run(acc, repo, command, *ms, kept)
    });
    // estimates are best effort: a failed write only loses the seed
    write_store(&estimates_file(dir), &store).unwrap_or(());
}

/// When a check should start and finish, as ms from now; each field is none when it cannot be known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Eta {
    pub start_ms: Option<u64>,
    pub done_ms: Option<u64>,
    pub run_ms: Option<u64>,
    /// `run_ms` comes from similar commands, not from this one's runs.
    pub similar: bool,
}

type Lane = Option<u64>;

fn plus(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    left?.checked_add(right?)
}

/// Known lanes first, earliest first, so the next check takes the lane that frees first.
fn sort_lanes(mut lanes: Vec<Lane>) -> Vec<Lane> {
    lanes.sort_by(|left, right| left.unwrap_or(u64::MAX).cmp(&right.unwrap_or(u64::MAX)));
    lanes
}

/// The ETA of every live ticket (keyed by [`file_name`]) from a queue in queue order.
///
/// Runs share `slots` lanes: a waiting check starts when the first lane frees up. A check with no
/// `run_ms` has no `done_ms`, and while it holds a lane no later check gets a `start_ms`, since that lane could free at any time. `redact` redacts commands.
pub fn queue_etas(
    live: &[Ticket],
    predictor: &Predictor,
    slots: usize,
    now_ms: i64,
    redact: &dyn Fn(&str) -> String,
) -> BTreeMap<String, Eta> {
    queue_etas_with(live, slots, now_ms, &|item| {
        let command = redact(&item.command);

        if item.is_running() {
            predictor.predict_running(&item.repo, &command)
        } else {
            predictor.predict(&item.repo, &command)
        }
    })
}

/// [`queue_etas`] with the usual run time of each ticket given by `run_of`.
#[must_use]
pub fn queue_etas_with(
    live: &[Ticket],
    slots: usize,
    now_ms: i64,
    run_of: &dyn Fn(&Ticket) -> Option<Prediction>,
) -> BTreeMap<String, Eta> {
    let (running, waiting): (Vec<&Ticket>, Vec<&Ticket>) =
        live.iter().partition(|item| item.is_running());

    let running_etas: Vec<(String, Eta)> = running
        .iter()
        .copied()
        .map(|item| {
            let found = run_of(item);
            let run_ms = found.map(|found| found.run_ms);
            let elapsed =
                u64::try_from(now_ms.saturating_sub(item.running_since_ms.unwrap_or(now_ms)))
                    .unwrap_or(0);
            (
                file_name(item),
                Eta {
                    start_ms: Some(0),
                    done_ms: run_ms.map(|res| res.saturating_sub(elapsed)),
                    run_ms,
                    similar: found.is_some_and(|found| found.similar),
                },
            )
        })
        .collect();

    let free = slots.saturating_sub(running.len());
    let mut lanes = sort_lanes(
        running_etas
            .iter()
            .map(|(_, err)| err.done_ms)
            .chain(std::iter::repeat_n(Some(0), free))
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
            Some(first.flatten().unwrap_or(0))
        };
        let found = run_of(item);
        let run_ms = found.map(|found| found.run_ms);
        let done_ms = plus(start_ms, run_ms);

        etas.push((
            file_name(item),
            Eta {
                start_ms,
                done_ms,
                run_ms,
                similar: found.is_some_and(|found| found.similar),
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
pub fn last_done_ms(done_ms_list: &[Option<u64>]) -> Option<u64> {
    done_ms_list
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()
        .map(|all| all.into_iter().fold(0, u64::max))
}

/// `. Estimate: start in ~2m, run ~3m10s`, with each part only when it is known, or empty when neither is.
#[must_use]
pub fn eta_summary(eta: Option<&Eta>) -> String {
    let parts: Vec<String> = eta
        .into_iter()
        .flat_map(|err| {
            [
                err.start_ms
                    .map(|ms| format!("start in ~{}", format_duration(ms))),
                err.run_ms.map(|ms| {
                    let from = if err.similar {
                        " (from similar commands)"
                    } else {
                        ""
                    };

                    format!("run ~{}{from}", format_duration(ms))
                }),
            ]
        })
        .flatten()
        .collect();

    if parts.is_empty() {
        String::new()
    } else {
        format!(". Estimate: {}", parts.join(", "))
    }
}

/// [`format_duration`] of a whole number of milliseconds.
#[must_use]
pub fn format_elapsed(ms: i64) -> String {
    format_duration(u64::try_from(ms).unwrap_or(0))
}

/// A duration as `42s`, `3m05s` or `2h07m`.
#[must_use]
pub fn format_duration(ms: u64) -> String {
    let secs = ms.saturating_add(500) / 1000;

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

    fn store(runs: &[u64]) -> Store {
        Store::from([("cmd r build".to_owned(), runs.to_vec())])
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
            peak_bytes: None,
            run_pid: running_since.map(|_| pid),
            running_since_ms: running_since,
            hold: None,
            lane: None,
            requeued_at_ms: None,
            armada: None,
        }
    }

    fn etas(
        running: &[Ticket],
        waiting: &[Ticket],
        store: &Store,
        slots: usize,
        now: i64,
    ) -> Vec<(i64, Eta)> {
        let live: Vec<Ticket> = running.iter().chain(waiting).cloned().collect();
        let predictor = Predictor::new(store.clone(), BTreeMap::new(), None);
        let by_name = queue_etas(&live, &predictor, slots, now, &|ch| ch.to_owned());
        running
            .iter()
            .chain(waiting)
            .map(|item| {
                (
                    item.pid,
                    by_name.get(&file_name(item)).copied().unwrap_or_default(),
                )
            })
            .collect()
    }

    #[rstest]
    #[case::odd(&[3, 1, 2], 2, 3)]
    #[case::even(&[4, 1, 3, 2], 2, 4)]
    #[case::one(&[7], 7, 7)]
    fn median_and_worst_of_runs(#[case] runs: &[u64], #[case] expected: u64, #[case] worst: u64) {
        assert_eq!(
            recorded_for(&store(runs), "r", "build"),
            Some(Estimate {
                run_ms: expected,
                runs: runs.len(),
                max_ms: worst
            })
        );
    }

    #[test]
    fn no_estimate_before_a_run_or_for_a_long_command() {
        assert_eq!(recorded_for(&store(&[]), "r", "build"), None);
        assert_eq!(recorded_for(&store(&[1]), "r", "other"), None);
        let long = "x".repeat(REDACTED_MAX_CHARS);
        let string = Store::from([(store_key("r", &long), vec![1])]);
        assert_eq!(recorded_for(&string, "r", &long), None);
    }

    #[test]
    fn the_peak_is_the_highest_of_the_kept_runs() {
        let dir = tempfile::tempdir().unwrap();

        for bytes in [900, 500, 700] {
            record_peak(dir.path(), "r", "build", bytes, 3);
        }
        assert_eq!(peak_for(&read_peaks(dir.path()), "r", "build"), Some(900));

        record_peak(dir.path(), "r", "build", 600, 3);
        let kept = read_peaks(dir.path());
        assert_eq!(peak_for(&kept, "r", "build"), Some(700));
        assert_eq!(peak_for(&kept, "r", "other"), None);
    }

    #[test]
    fn keeps_the_last_twenty_runs() {
        let string = (1..=25_u64).fold(Store::new(), |acc, idx| {
            with_run(acc, "r", "build", idx, 20)
        });
        let runs = string.get("cmd r build").cloned().unwrap_or_default();
        assert_eq!(
            (runs.len(), runs.first().copied(), runs.last().copied()),
            (20, Some(6), Some(25))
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
        assert_eq!(read_estimates(dir.path()), store(&[1000, 2000]));

        record_run_time(dir.path(), "r", "build", 3000, 20);
        assert_eq!(read_estimates(dir.path()), store(&[1000, 2000, 3000]));
    }

    #[test]
    fn a_missing_or_torn_store_is_empty_and_seeding_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_estimates(dir.path()), Store::new());

        seed_estimates(
            dir.path(),
            &[
                ("r".to_owned(), "build".to_owned(), 5),
                ("r".to_owned(), "build".to_owned(), 7),
            ],
            20,
        );
        assert_eq!(read_estimates(dir.path()), store(&[5, 7]));

        seed_estimates(dir.path(), &[("r".to_owned(), "build".to_owned(), 99)], 20);
        assert_eq!(read_estimates(dir.path()), store(&[5, 7]));
    }

    #[test]
    fn waiting_checks_take_the_first_free_lane() {
        let string = store(&[10_000]);
        let run = [ticket(1, "build", Some(0))];
        let wait = [ticket(2, "build", None), ticket(3, "build", None)];

        let one_lane = etas(&run, &wait, &string, 1, 4_000);
        assert_eq!(
            one_lane.first().map(|err| err.1),
            Some(Eta {
                start_ms: Some(0),
                done_ms: Some(6_000),
                run_ms: Some(10_000),
                similar: false
            })
        );
        assert_eq!(
            one_lane.get(1).map(|err| err.1),
            Some(Eta {
                start_ms: Some(6_000),
                done_ms: Some(16_000),
                run_ms: Some(10_000),
                similar: false
            })
        );
        assert_eq!(
            one_lane.get(2).map(|err| err.1),
            Some(Eta {
                start_ms: Some(16_000),
                done_ms: Some(26_000),
                run_ms: Some(10_000),
                similar: false
            })
        );

        let two_lanes = etas(&run, &wait, &string, 2, 4_000);
        assert_eq!(two_lanes.get(1).and_then(|err| err.1.start_ms), Some(0));
        assert_eq!(two_lanes.get(2).and_then(|err| err.1.start_ms), Some(6_000));
    }

    #[test]
    fn an_unknown_run_blocks_every_later_start() {
        let string = store(&[10_000]);
        let run = [ticket(1, "unknown", Some(0))];
        let wait = [ticket(2, "build", None)];
        let err = etas(&run, &wait, &string, 1, 1_000);

        assert_eq!(
            err.first().map(|err| err.1),
            Some(Eta {
                start_ms: Some(0),
                done_ms: None,
                run_ms: None,
                similar: false
            })
        );
        assert_eq!(
            err.get(1).map(|err| err.1),
            Some(Eta {
                start_ms: None,
                done_ms: None,
                run_ms: Some(10_000),
                similar: false
            })
        );
    }

    #[rstest]
    #[case(0, "0s")]
    #[case(41_600, "42s")]
    #[case(185_000, "3m05s")]
    #[case(7_620_000, "2h07m")]
    fn durations(#[case] ms: u64, #[case] expected: &str) {
        assert_eq!(format_duration(ms), expected);
    }

    #[test]
    fn summaries_name_only_what_is_known() {
        let both = Eta {
            start_ms: Some(120_000),
            done_ms: None,
            run_ms: Some(190_000),
            similar: false,
        };
        assert_eq!(
            eta_summary(Some(&both)),
            ". Estimate: start in ~2m00s, run ~3m10s"
        );
        assert_eq!(
            eta_summary(Some(&Eta {
                run_ms: Some(5_000),
                ..Eta::default()
            })),
            ". Estimate: run ~5s"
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
        assert_eq!(last_done_ms(&[Some(5), Some(9)]), Some(9));
        assert_eq!(last_done_ms(&[Some(5), None]), None);
    }
}
