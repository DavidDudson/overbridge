//! The GPU time of a measured check: its processes' shares, sampled while it runs, on the machines that
//! report use per process (Linux with NVIDIA or amdgpu).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ob_proc::darwin;

use crate::cgroup;

const DRM: &str = "/sys/class/drm";
/// A run shorter than this has no reading.
const FIRST: Duration = Duration::from_secs(1);
const EVERY: Duration = Duration::from_secs(5);

/// The percent of one GPU that the run's processes used in a sample.
fn percent_of(shares: &BTreeMap<u32, f64>, members: &BTreeSet<u32>) -> f64 {
    shares
        .iter()
        .filter(|(pid, _)| members.contains(pid))
        .fold(0.0, |sum, (_, share)| sum + share)
}

/// The time one whole GPU would have needed for `percent` of it over `span`.
fn busy_ms(percent: f64, span: Duration) -> f64 {
    span.as_secs_f64() * 1_000.0 * percent / 100.0
}

/// GPU milliseconds of the whole run; none where no sample was read. The time after the last tick is counted
/// at its share, and a tick that could not be read counts as idle.
fn watch(report: &Path, stopped: &Receiver<()>) -> Option<f64> {
    let mut total = None;
    let mut last = 0.0;
    let mut since = Instant::now();
    let mut wait = FIRST;
    while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
        wait = EVERY;
        let shares = ob_proc::gpu::processes(Path::new(DRM), &darwin::run);
        let span = since.elapsed();
        since = Instant::now();
        let percent = shares.map(|shares| percent_of(&shares, &cgroup::members(report)));
        total = percent.map_or(total, |percent| {
            Some(total.unwrap_or(0.0) + busy_ms(percent, span))
        });
        last = percent.unwrap_or(0.0);
    }

    total.map(|total| total + busy_ms(last, since.elapsed()))
}

/// Samples until finished or dropped, without holding up the run it watches.
pub(crate) struct Meter {
    stop: Sender<()>,
    sampler: JoinHandle<Option<f64>>,
}

impl Meter {
    /// None where this machine has no NVIDIA or amdgpu card to ask.
    pub(crate) fn start(report: PathBuf) -> Option<Self> {
        let drm = Path::new(DRM);
        let readable = cfg!(target_os = "linux")
            && ob_proc::gpu::cards(drm)
                .any(|card| ob_proc::gpu::nvidia(&card) || ob_proc::gpu::amd(&card));
        if !readable {
            return None;
        }
        let (stop, stopped) = mpsc::channel();
        let sampler = thread::spawn(move || watch(&report, &stopped));

        Some(Self { stop, sampler })
    }

    /// Stop sampling and wait for a sample under way, so no `nvidia-smi` outlives the check.
    pub(crate) fn finish(self) -> Option<u64> {
        drop(self.stop);
        let total = self.sampler.join().ok().flatten()?;

        format!("{total:.0}").parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_counts_only_the_runs_own_processes() {
        let shares = BTreeMap::from([(7, 40.0), (8, 90.0), (9, 10.0)]);

        let used = busy_ms(
            percent_of(&shares, &BTreeSet::from([7, 9])),
            Duration::from_secs(4),
        );

        assert!((used - 2_000.0).abs() < f64::EPSILON, "{used}");
    }
}
