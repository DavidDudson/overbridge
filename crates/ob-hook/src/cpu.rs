//! How busy the CPU was, from `/proc/stat`: what `cpuTimes` and `cpuBusyPercent` in `src/check-queue.ts` read through Node's `os.cpus()`.

use std::fs;
use std::thread;
use std::time::Duration;

use ob_fs::{Pace as _, SystemPace};

/// How long the gate watches the CPU for one sample.
const WINDOW: Duration = Duration::from_millis(500);

/// Idle and total ticks of every core so far, summed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Times {
    idle: f64,
    total: f64,
}

/// The summed times and the core count of a `/proc/stat` text: the per-core `cpuN` lines, with `user nice sys idle irq` as Node counts them.
pub(crate) fn parse_cpus(text: &str) -> Option<(Times, u32)> {
    let mut cores = 0_u32;
    let mut times = Times {
        idle: 0.0,
        total: 0.0,
    };

    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else {
            continue;
        };

        if !name.strip_prefix("cpu").is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            continue;
        }

        let ticks: Vec<f64> = fields.map(str::parse).collect::<Result<_, _>>().ok()?;
        let at = |index: usize| ticks.get(index).copied();
        let (user, nice, sys, idle) = (at(0)?, at(1)?, at(2)?, at(3)?);
        let irq = at(5).unwrap_or(0.0);

        times.idle += idle;
        times.total += user + nice + sys + irq + idle;
        cores = cores.saturating_add(1);
    }

    (cores > 0).then_some((times, cores))
}

/// How busy every core was in percent between two readings; none when no time passed.
pub(crate) fn busy_percent(before: Times, after: Times) -> Option<f64> {
    let total = after.total - before.total;

    (total > 0.0).then(|| 100.0 * (1.0 - (after.idle - before.idle) / total))
}

/// Sample the CPU over `WINDOW`: `read` gives the `/proc/stat` text and `sleep` waits. None when it cannot be read.
pub(crate) fn sample(read: &dyn Fn() -> Option<String>, sleep: &dyn Fn(Duration)) -> Option<f64> {
    let (before, _) = parse_cpus(&read()?)?;

    sleep(WINDOW);

    busy_percent(before, parse_cpus(&read()?)?.0)
}

fn read_stat() -> Option<String> {
    fs::read_to_string("/proc/stat").ok()
}

/// The CPU use over the last half second of this machine; none where there is no `/proc/stat`.
#[must_use]
pub fn system_sample() -> Option<f64> {
    sample(&read_stat, &|span| SystemPace.pause(span))
}

/// The number of cores, as Node's `cpus().length` counts them; the available parallelism where there is no `/proc/stat`.
#[must_use]
pub fn system_cores() -> u32 {
    read_stat().and_then(|stat| parse_cpus(&stat)).map_or_else(
        || {
            thread::available_parallelism()
                .ok()
                .and_then(|count| u32::try_from(count.get()).ok())
                .unwrap_or(1)
        },
        |(_, cores)| cores,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;

    use super::*;

    const STAT: &str =
        "cpu  40 0 20 130 0 0 0 0\ncpu0 10 0 5 35 0 0 0 0\ncpu1 30 0 15 95 0 0 0 0\nintr 1 2 3\n";

    #[test]
    fn the_per_core_lines_are_summed_and_counted() {
        assert_eq!(
            parse_cpus(STAT),
            Some((
                Times {
                    idle: 130.0,
                    total: 190.0
                },
                2
            ))
        );
    }

    #[test]
    fn text_without_cores_is_unreadable() {
        assert_eq!(parse_cpus("cpu  1 2 3 4\nmem 5\n"), None);
        assert_eq!(parse_cpus("cpu0 1 2 x 4\n"), None);
    }

    #[test]
    fn busy_is_the_share_of_the_window_not_idle() {
        let before = Times {
            idle: 100.0,
            total: 200.0,
        };
        let after = Times {
            idle: 130.0,
            total: 300.0,
        };

        assert_eq!(busy_percent(before, after), Some(70.0));
        assert_eq!(busy_percent(before, before), None);
    }

    #[test]
    fn a_sample_reads_twice_around_the_window() {
        let reads = Cell::new(0);
        let slept = Cell::new(Duration::ZERO);
        let read = || {
            reads.set(reads.get() + 1);

            Some(if reads.get() == 1 {
                "cpu0 10 0 0 90 0 0 0 0\n".to_owned()
            } else {
                "cpu0 60 0 0 140 0 0 0 0\n".to_owned()
            })
        };

        assert_eq!(sample(&read, &|duration| slept.set(duration)), Some(50.0));
        assert_eq!(slept.get(), WINDOW);
        assert_eq!(sample(&|| None, &|_| ()), None);
    }
}
