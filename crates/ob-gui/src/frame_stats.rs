//! Kept for `OB_GUI_BENCH` runs. The idle render count is exact, so it gates against a ceiling and the base build without a
//! wall clock. The build time is a nearest-rank p95 compared against the base; it covers building a frame's element tree, not
//! the layout and paint after it.

use std::time::Duration;

/// Later renders still count.
const KEPT_SAMPLES: usize = 4096;

#[derive(Debug, Default)]
pub(crate) struct FrameStats {
    renders: u64,
    micros: Vec<u64>,
    settled_at: Option<u64>,
    frozen_at: Option<u64>,
}

impl FrameStats {
    pub(crate) fn record(&mut self, took: Duration) {
        self.renders = self.renders.saturating_add(1);
        if self.micros.len() < KEPT_SAMPLES {
            self.micros
                .push(u64::try_from(took.as_micros()).unwrap_or(u64::MAX));
        }
    }

    pub(crate) const fn renders(&self) -> u64 {
        self.renders
    }

    /// Starts the idle hold; the startup renders before it are not idle.
    pub(crate) const fn settle(&mut self) {
        self.settled_at = Some(self.renders);
    }

    /// Ends the idle hold.
    pub(crate) const fn freeze(&mut self) {
        self.frozen_at = Some(self.renders);
    }

    /// Up to now while not frozen; none before a `settle`.
    pub(crate) fn idle_renders(&self) -> u64 {
        let end = self.frozen_at.unwrap_or(self.renders);
        end.saturating_sub(self.settled_at.unwrap_or(end))
    }

    /// Microseconds, nearest rank; 0 with no samples.
    pub(crate) fn p95_micros(&self) -> u64 {
        self.p95_micros_since(0)
    }

    /// The p95 of the renders after the first `from`, of those still kept.
    pub(crate) fn p95_micros_since(&self, from: u64) -> u64 {
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        let mut sorted = self.micros.get(from..).unwrap_or_default().to_vec();
        sorted.sort_unstable();
        let count = sorted.len();
        let rank = count.saturating_mul(95).div_ceil(100);
        rank.checked_sub(1)
            .and_then(|index| sorted.get(index))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn report(&self) -> String {
        format!(
            "idle_renders={}\nbuild_p95_us={}",
            self.idle_renders(),
            self.p95_micros()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats_of(times: &[u64]) -> FrameStats {
        let mut stats = FrameStats::default();
        for micros in times {
            stats.record(Duration::from_micros(*micros));
        }
        stats
    }

    #[test]
    fn the_p95_is_the_nearest_rank() {
        let twenty: Vec<u64> = (1..=20).collect();
        let cases: [(&[u64], u64); 4] = [(&[], 0), (&[7], 7), (&[9, 1, 5], 9), (&twenty, 19)];
        for (times, want) in cases {
            assert_eq!(stats_of(times).p95_micros(), want, "{times:?}");
        }
    }

    #[test]
    fn a_later_p95_leaves_out_the_earlier_renders() {
        let stats = stats_of(&[900, 900, 3, 5]);
        assert_eq!(stats.p95_micros_since(2), 5);
        assert_eq!(stats.p95_micros_since(9), 0);
    }

    #[test]
    fn only_renders_between_settle_and_freeze_are_idle() {
        let mut stats = stats_of(&[1, 1, 1]);
        assert_eq!(stats.idle_renders(), 0, "no hold yet");
        stats.settle();
        stats.record(Duration::from_micros(1));
        stats.record(Duration::from_micros(1));
        assert_eq!(stats.idle_renders(), 2, "counting while held");
        stats.freeze();
        stats.record(Duration::from_micros(1));
        assert_eq!(stats.idle_renders(), 2, "frozen at the end of the hold");
        assert_eq!(stats.report(), "idle_renders=2\nbuild_p95_us=1");
    }

    #[test]
    fn renders_past_the_kept_samples_still_count() {
        let mut stats = FrameStats::default();
        stats.settle();
        for _ in 0..KEPT_SAMPLES + 10 {
            stats.record(Duration::from_micros(3));
        }
        assert_eq!(
            stats.idle_renders(),
            u64::try_from(KEPT_SAMPLES + 10).unwrap_or(0)
        );
        assert_eq!(stats.micros.len(), KEPT_SAMPLES);
    }
}
