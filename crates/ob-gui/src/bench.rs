//! What an `OB_GUI_BENCH` run reads about its own process. Linux only: elsewhere every figure is 0.

use std::fs;

/// `/proc` counts CPU time in hundredths of a second on every Linux this runs on.
const MS_PER_TICK: u64 = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    /// User and system time of every thread.
    pub(crate) cpu_ms: u64,
    /// Private anonymous memory, which leaves out the binary, fonts and shared driver pages.
    pub(crate) anon_kib: u64,
}

impl Usage {
    pub(crate) fn now() -> Self {
        let read = |path| fs::read_to_string(path).unwrap_or_default();
        Self {
            cpu_ms: cpu_ms(&read("/proc/self/stat")),
            anon_kib: anon_kib(&read("/proc/self/status")),
        }
    }
}

/// The command name may hold spaces and parentheses, so the fields are counted from its last `)`.
fn cpu_ms(stat: &str) -> u64 {
    stat.rsplit_once(')').map_or(0, |(_, rest)| {
        rest.split_whitespace()
            .skip(11)
            .take(2)
            .filter_map(|ticks| ticks.parse::<u64>().ok())
            .sum::<u64>()
            .saturating_mul(MS_PER_TICK)
    })
}

fn anon_kib(status: &str) -> u64 {
    status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn cpu_time_is_user_plus_system_past_a_name_with_spaces() {
        let stat = "7 (ob gui) x) S 1 7 7 0 -1 4194560 10 0 0 0 250 50 0 0 20 0 9";
        assert_eq!(cpu_ms(stat), 3000);
        assert_eq!(cpu_ms(""), 0);
    }

    #[test]
    fn anonymous_memory_is_read_in_kib() {
        let status = "VmRSS:\t  900 kB\nRssAnon:\t  512 kB\n";
        assert_eq!(anon_kib(status), 512);
        assert_eq!(anon_kib("VmRSS:\t 900 kB"), 0);
    }
}
