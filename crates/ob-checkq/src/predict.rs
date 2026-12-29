//! What a check is likely to take: its recent runs scaled to the machine's load now, else similar
//! commands' runs.
//!
//! Loads live apart from the run times, in `<meta>/check-samples.json`, so the estimate store keeps
//! the format earlier builds read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::estimate::{Store, median, read_estimates, recorded_for, store_key};

/// A passed run: how long it took and the 1-minute load it started under, in percent of the cores.
pub type Sample = (u64, u64);

/// Passed runs (oldest first) per key from [`store_key`].
pub type Samples = BTreeMap<String, Vec<Sample>>;

/// The newest runs an estimate reads; older ones say less about the next.
const RECENT: usize = 10;
/// The fewest sampled runs of a command before they replace its plain run times.
const MIN_SAMPLES: usize = 3;
/// The fewest sampled runs of a command for its runs to count towards the load factors.
const MIN_FITTED: usize = 5;
/// The fewest ratios before a load band's factor is used.
const MIN_BAND: usize = 30;
/// The upper load percent of every band but the last.
const BAND_TOPS: [u64; 3] = [35, 70, 140];
/// Ratios and factors are kept in thousandths.
const UNIT: u64 = 1_000;

/// How long a run is expected to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prediction {
    pub run_ms: u64,
    /// Taken from other commands, since this one has no run yet.
    pub similar: bool,
}

#[must_use]
pub fn samples_file(dir: &Path) -> PathBuf {
    dir.join("check-samples.json")
}

#[must_use]
pub fn read_samples(dir: &Path) -> Samples {
    std::fs::read_to_string(samples_file(dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Add a passed run and the load it started under. Best effort, as the run times are.
pub fn record_sample(dir: &Path, repo: &str, redacted_command: &str, sample: Sample, kept: usize) {
    let mut samples = read_samples(dir);
    let runs = samples
        .entry(store_key(repo, redacted_command))
        .or_default();
    runs.push(sample);
    runs.drain(..runs.len().saturating_sub(kept));

    if let Ok(text) = serde_json::to_string(&samples) {
        // a lost sample only makes one estimate rougher
        ob_fs::write_atomic(&samples_file(dir), format!("{text}\n").as_bytes()).unwrap_or(());
    }
}

/// The 1-minute load average in percent of `cores`.
#[must_use]
pub fn percent_of_cores(load1: f64, cores: f64) -> u64 {
    format!("{:.0}", (load1.max(0.0) / cores.max(1.0) * 100.0).min(1e6))
        .parse()
        .unwrap_or(0)
}

/// This machine's load now; none where it cannot be read.
#[must_use]
pub fn system_load_percent() -> Option<u64> {
    let load1 = if cfg!(target_os = "macos") {
        ob_proc::darwin::load1(&ob_proc::darwin::run)?
    } else {
        let text = std::fs::read_to_string("/proc/loadavg").ok()?;
        text.split_whitespace().next()?.parse().ok()?
    };
    let cores = u32::try_from(std::thread::available_parallelism().ok()?.get()).ok()?;

    Some(percent_of_cores(load1, f64::from(cores)))
}

fn over(value: u64, by: u64) -> u64 {
    value.checked_div(by).unwrap_or(0)
}

fn band(load: u64) -> usize {
    BAND_TOPS.iter().take_while(|top| load >= **top).count()
}

/// How much longer than its command's median a run takes in each load band, in thousandths; none
/// for a band with too few runs to tell.
fn load_factors(samples: &Samples) -> [Option<u64>; 4] {
    let ratios: Vec<(usize, u64)> = samples
        .values()
        .filter(|runs| runs.len() >= MIN_FITTED)
        .flat_map(|runs| {
            let usual = median(&runs.iter().map(|run| run.0).collect::<Vec<_>>()).max(1);

            runs.iter()
                .map(move |run| (band(run.1), over(run.0.saturating_mul(UNIT), usual)))
        })
        .collect();

    std::array::from_fn(|at| {
        let found: Vec<u64> = ratios
            .iter()
            .filter(|(band, _)| *band == at)
            .map(|(_, ratio)| *ratio)
            .collect();

        (found.len() >= MIN_BAND).then(|| median(&found).max(1))
    })
}

/// The words of `command` that say what it runs: no environment settings, and no flags but the
/// package ones. Words after `--` go to the tool underneath, so they are left out.
#[must_use]
pub fn close_key(command: &str) -> String {
    let mut words = command
        .split_whitespace()
        .skip_while(|word| *word == "env" || word.contains('='))
        .take_while(|word| *word != "--");
    let mut kept: Vec<&str> = Vec::new();

    while let Some(word) = words.next() {
        if matches!(word, "-p" | "--package") {
            kept.extend(words.next().into_iter().flat_map(|name| ["-p", name]));
        } else if let Some(name) = word
            .strip_prefix("--package=")
            .or_else(|| word.strip_prefix("-p").filter(|name| !name.is_empty()))
        {
            kept.extend(["-p", name]);
        } else if let Some(("--target" | "--targets", task)) = word.split_once('=') {
            // which task runs, not how it runs
            kept.push(task);
        } else if !word.starts_with('-') {
            kept.push(word);
        }
    }

    kept.join(" ")
}

/// The program and task of `command`, without what it was aimed at.
fn head_key(command: &str) -> String {
    let close = close_key(command);
    let words: Vec<&str> = close
        .split(' ')
        .take_while(|word| *word != "-p" && !word.contains(['/', '.']))
        .take(3)
        .collect();

    words.join(" ")
}

/// The run times, their loads and the load factors, read once for many estimates.
#[derive(Debug, Clone, Default)]
pub struct Predictor {
    runs: Store,
    samples: Samples,
    factors: [Option<u64>; 4],
    load: Option<u64>,
}

impl Predictor {
    #[must_use]
    pub fn new(runs: Store, samples: Samples, load: Option<u64>) -> Self {
        Self {
            factors: load_factors(&samples),
            runs,
            samples,
            load,
        }
    }

    /// From the stores in `dir`, for the load now.
    #[must_use]
    pub fn read(dir: &Path) -> Self {
        Self::new(
            read_estimates(dir),
            read_samples(dir),
            system_load_percent(),
        )
    }

    /// Every command's kept run times.
    #[must_use]
    pub const fn runs(&self) -> &Store {
        &self.runs
    }

    fn factor(&self, load: u64) -> Option<u64> {
        self.factors.get(band(load)).copied().flatten()
    }

    /// A run's time moved from the load it started under to the load now. Unchanged within one
    /// band, or when either band's factor is unknown: half a correction could point the wrong way.
    fn moved(&self, (run_ms, from): Sample, to: u64) -> u64 {
        match (self.factor(from), self.factor(to)) {
            (Some(from), Some(to)) => over(
                over(run_ms.saturating_mul(UNIT), from).saturating_mul(to),
                UNIT,
            ),
            _ => run_ms,
        }
    }

    /// The median of the command's sampled runs, each moved from its own load to the load now.
    fn scaled(&self, key: &str) -> Option<u64> {
        let now = self.load?;
        let runs = self.samples.get(key)?;
        let recent: Vec<u64> = runs
            .iter()
            .skip(runs.len().saturating_sub(RECENT))
            .map(|run| self.moved(*run, now))
            .collect();

        (recent.len() >= MIN_SAMPLES).then(|| median(&recent))
    }

    fn exact(&self, repo: &str, redacted_command: &str, scale: bool) -> Option<u64> {
        // a command at the redaction cap cannot be told from another
        recorded_for(&self.runs, repo, redacted_command)?;
        let key = store_key(repo, redacted_command);

        scale.then(|| self.scaled(&key)).flatten().or_else(|| {
            let runs = self.runs.get(&key)?;

            Some(median(
                runs.get(runs.len().saturating_sub(RECENT)..)
                    .unwrap_or(runs),
            ))
        })
    }

    /// The middle of the usual times of `repo`'s commands that `key_of` cannot tell from this one.
    fn like(&self, repo: &str, command: &str, key_of: fn(&str) -> String) -> Option<u64> {
        let wanted = key_of(command);
        let prefix = store_key(repo, "");
        let usual: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, runs)| !runs.is_empty())
            .filter(|(key, _)| {
                key.strip_prefix(&prefix)
                    .is_some_and(|other| key_of(other) == wanted)
            })
            .map(|(_, runs)| median(runs))
            .collect();

        (!wanted.is_empty() && !usual.is_empty()).then(|| median(&usual))
    }

    /// The expected run time of the (redacted) command in `repo`; none when nothing like it ran.
    #[must_use]
    pub fn predict(&self, repo: &str, redacted_command: &str) -> Option<Prediction> {
        self.find(repo, redacted_command, true)
    }

    /// [`Self::predict`] for a run already going: its own work is in the load now, so its time is
    /// not moved to that load.
    #[must_use]
    pub fn predict_running(&self, repo: &str, redacted_command: &str) -> Option<Prediction> {
        self.find(repo, redacted_command, false)
    }

    fn find(&self, repo: &str, redacted_command: &str, scale: bool) -> Option<Prediction> {
        if let Some(run_ms) = self.exact(repo, redacted_command, scale) {
            return Some(Prediction {
                run_ms,
                similar: false,
            });
        }

        self.like(repo, redacted_command, close_key)
            .or_else(|| self.like(repo, redacted_command, head_key))
            .map(|run_ms| Prediction {
                run_ms,
                similar: true,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn runs(entries: &[(&str, &[u64])]) -> Store {
        entries
            .iter()
            .map(|(command, ms)| (store_key("r", command), ms.to_vec()))
            .collect()
    }

    /// Thirty idle runs of 1s and thirty busy ones of 3s, so a busy run takes 1.5x its command's
    /// median and an idle one 0.5x.
    fn loaded() -> Samples {
        let mixed: Vec<Sample> = (0..60)
            .map(|at| {
                if at % 2 == 0 {
                    (1_000, 10)
                } else {
                    (3_000, 200)
                }
            })
            .collect();

        Samples::from([(store_key("r", "build"), mixed)])
    }

    #[rstest]
    #[case::idle(Some(10), 1_000)]
    #[case::busy(Some(200), 3_000)]
    #[case::unknown_load(None, 2_000)]
    fn scales_recent_runs_to_the_load_now(#[case] load: Option<u64>, #[case] expected: u64) {
        let predictor = Predictor::new(runs(&[("build", &[2_000])]), loaded(), load);

        assert_eq!(
            predictor.predict("r", "build").map(|found| found.run_ms),
            Some(expected)
        );
    }

    #[rstest]
    #[case::other_flags("cargo test -p a --locked", Some((5_000, true)))]
    #[case::other_package("cargo test -p c", Some((7_000, true)))]
    #[case::other_task("cargo doc", None)]
    #[case::exact("cargo test -p b", Some((9_000, false)))]
    fn falls_back_to_similar_commands(
        #[case] command: &str,
        #[case] expected: Option<(u64, bool)>,
    ) {
        let predictor = Predictor::new(
            runs(&[("cargo test -p a", &[5_000]), ("cargo test -p b", &[9_000])]),
            Samples::new(),
            Some(10),
        );

        assert_eq!(
            predictor
                .predict("r", command)
                .map(|found| (found.run_ms, found.similar)),
            expected
        );
    }

    #[test]
    fn a_running_check_keeps_its_time_on_a_busy_machine() {
        let predictor = Predictor::new(runs(&[("build", &[2_000])]), loaded(), Some(200));

        assert_eq!(
            predictor
                .predict_running("r", "build")
                .map(|found| found.run_ms),
            Some(2_000)
        );
    }

    #[test]
    fn only_the_newest_runs_count() {
        let old = [[9_000; 10], [1_000; 10]].concat();
        let predictor = Predictor::new(runs(&[("build", &old)]), Samples::new(), None);

        assert_eq!(
            predictor.predict("r", "build").map(|found| found.run_ms),
            Some(1_000)
        );
    }

    #[rstest]
    #[case("env A=1 cargo test -p x --locked -- --nocapture", "cargo test -p x")]
    #[case("cargo test --package=x", "cargo test -p x")]
    #[case("cargo test -px", "cargo test -p x")]
    #[case("nx run-many --target=lint -p a", "nx run-many lint -p a")]
    #[case("vitest run src/a.spec.ts --coverage", "vitest run src/a.spec.ts")]
    fn close_commands_share_a_key(#[case] command: &str, #[case] expected: &str) {
        assert_eq!(close_key(command), expected);
    }

    #[test]
    fn samples_are_capped_and_read_back() {
        let dir = tempfile::tempdir().unwrap();

        for ms in [1, 2, 3] {
            record_sample(dir.path(), "r", "build", (ms, 40), 2);
        }

        assert_eq!(
            read_samples(dir.path()).get(&store_key("r", "build")),
            Some(&vec![(2, 40), (3, 40)])
        );
    }
}
