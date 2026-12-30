//! Per-process job cost counters: a spawn path counts, a job reads `JobUse::now` before and after and takes the difference.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rustix::time::{ClockId, clock_gettime};

pub mod gh;
pub mod spawns;

static CHILDREN: AtomicU64 = AtomicU64::new(0);
static GH: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicBool = AtomicBool::new(false);

pub fn count_child() {
    CHILDREN.fetch_add(1, Ordering::Relaxed);
}

pub fn count_gh() {
    GH.fetch_add(1, Ordering::Relaxed);
}

/// Every spawn site calls it: `args` are the words after the program name, of which only a known subcommand is kept.
pub fn count_spawn<Arg: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: impl IntoIterator<Item = Arg>,
) {
    count_child();
    spawns::site(program.as_ref(), args);

    if program.as_ref() == "gh" {
        count_gh();
    }
}

/// For a job that exits 0 but failed, as a refresh that kept cached rows.
pub fn mark_failed() {
    FAILED.store(true, Ordering::Relaxed);
}

/// A job calls it as it starts.
pub fn clear_failed() {
    FAILED.store(false, Ordering::Relaxed);
}

#[must_use]
pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JobUse {
    pub cpu_ms: u64,
    pub children: u64,
    pub gh: u64,
}

impl JobUse {
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            cpu_ms: self.cpu_ms.saturating_sub(earlier.cpu_ms),
            children: self.children.saturating_sub(earlier.children),
            gh: self.gh.saturating_sub(earlier.gh),
        }
    }

    #[must_use]
    pub fn now() -> Self {
        let cpu = clock_gettime(ClockId::ProcessCPUTime);
        let secs = u64::try_from(cpu.tv_sec).unwrap_or(0);
        let nanos = u64::try_from(cpu.tv_nsec).unwrap_or(0);
        Self {
            cpu_ms: secs.saturating_mul(1000).saturating_add(nanos / 1_000_000),
            children: CHILDREN.load(Ordering::Relaxed),
            gh: GH.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case(JobUse { cpu_ms: 30, children: 3, gh: 2 }, JobUse { cpu_ms: 10, children: 1, gh: 1 }, JobUse { cpu_ms: 20, children: 2, gh: 1 })]
    #[case(JobUse { cpu_ms: 5, children: 0, gh: 0 }, JobUse { cpu_ms: 10, children: 1, gh: 1 }, JobUse::default())]
    fn use_is_a_delta_that_never_goes_negative(
        #[case] now: JobUse,
        #[case] before: JobUse,
        #[case] expected: JobUse,
    ) {
        assert_eq!(now.since(before), expected);
    }

    /// One test, because the counters are process-wide and the deltas must be exact.
    #[test]
    fn a_spawn_counts_a_child_and_a_gh_call_only_for_gh() {
        let delta = |program: &str| {
            let before = JobUse::now();

            count_spawn(program, ["x"]);

            let used = JobUse::now().since(before);

            (used.children, used.gh)
        };

        assert_eq!((delta("gh"), delta("jira")), ((1, 1), (1, 0)));
    }
}
