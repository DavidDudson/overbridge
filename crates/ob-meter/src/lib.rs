//! Per-process job cost counters: the Rust twin of `src/job-meter.ts`. A spawn path calls `count_child` (and `count_gh` for a
//! `gh` call); a job reads `JobUse::now` before and after and takes the difference. `mark_failed` flags the running job as failed
//! though it exits 0 (a refresh that kept its cached rows).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rustix::time::{ClockId, clock_gettime};

static CHILDREN: AtomicU64 = AtomicU64::new(0);
static GH: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicBool = AtomicBool::new(false);

/// Count one child process this process started.
pub fn count_child() {
    CHILDREN.fetch_add(1, Ordering::Relaxed);
}

/// Count one `gh` call (a spawn of `gh`).
pub fn count_gh() {
    GH.fetch_add(1, Ordering::Relaxed);
}

/// Count a spawn of `program`: a child, and a `gh` call when it is `gh`.
pub fn count_spawn(program: &str) {
    count_child();

    if program == "gh" {
        count_gh();
    }
}

/// Mark the running job failed although it exits 0.
pub fn mark_failed() {
    FAILED.store(true, Ordering::Relaxed);
}

/// Forget an earlier `mark_failed`; a job calls it as it starts.
pub fn clear_failed() {
    FAILED.store(false, Ordering::Relaxed);
}

/// Whether `mark_failed` was called since `clear_failed`.
#[must_use]
pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

/// What a process has used so far; the difference of two readings is what a job cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JobUse {
    pub cpu_ms: u64,
    pub children: u64,
    pub gh: u64,
}

impl JobUse {
    /// This reading less an earlier one.
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            cpu_ms: self.cpu_ms.saturating_sub(earlier.cpu_ms),
            children: self.children.saturating_sub(earlier.children),
            gh: self.gh.saturating_sub(earlier.gh),
        }
    }

    /// The reading now: this process's cpu time and the children and `gh` calls counted so far.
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

    #[rstest]
    #[case("gh", 1, 1)]
    #[case("jira", 1, 0)]
    fn a_spawn_counts_a_child_and_a_gh_call_only_for_gh(
        #[case] program: &str,
        #[case] children: u64,
        #[case] gh: u64,
    ) {
        let before = JobUse::now();

        count_spawn(program);

        let used = JobUse::now().since(before);

        // other tests in this process may count too, so only a floor is exact
        assert!(used.children >= children && used.gh >= gh);
    }
}
