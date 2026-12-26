//! Why a Perf row stands out, and which filter chips it matches.

use ob_proto::gui::Figure;
use ob_proto::gui::perf::{
    PerfCall, PerfChip, PerfCommand, PerfDenial, PerfError, PerfMarks, PerfUsage, PerfWorkspace,
};

/// The share of failed runs, in percent, that marks a command as failing.
const FAILING_PCT: i64 = 15;
/// A worst run this many times the mean, and over a minute, is spiky.
const SPIKY_TIMES: i64 = 3;
const SPIKY_FLOOR_MS: i64 = 60_000;
const LOW_CACHE_PCT: f64 = 80.0;
const CONTEXT_TOKENS: f64 = 140_000.0;
const BLOCKED_MS: f64 = 3_600_000.0;
const OVER_MEMORY_KB: f64 = 5.0 * 1024.0 * 1024.0;
const BUSY_CPU_PCT: f64 = 10.0;
const HOUR_MS: i64 = 3_600_000;
const RECURRING: i64 = 10;
/// A sample older than this says nothing about now.
const LIVE_MS: i64 = 900_000;

/// The first matching reason names the problem.
fn marks<const N: usize>(
    problems: [Option<String>; N],
    chips: impl IntoIterator<Item = Option<PerfChip>>,
) -> PerfMarks {
    PerfMarks {
        problem: problems.into_iter().flatten().next(),
        chips: chips.into_iter().flatten().collect(),
    }
}

fn why(on: bool, text: &str) -> Option<String> {
    on.then(|| text.to_owned())
}

/// `part` of `whole` rounded to the nearest whole number.
const fn times(part: i64, whole: i64) -> Option<i64> {
    part.saturating_add(whole / 2).checked_div(whole)
}

pub(crate) fn command(row: &PerfCommand) -> PerfMarks {
    let failing =
        row.failed > 0 && row.failed.saturating_mul(100) >= row.count.saturating_mul(FAILING_PCT);
    let mean = row.mean_ms.unwrap_or(0);
    let spiky = row.max_ms > SPIKY_FLOOR_MS && row.max_ms > mean.saturating_mul(SPIKY_TIMES);
    let mostly = row.failed.saturating_mul(2) > row.count;
    let failing_why = times(row.count, row.failed)
        .filter(|_| failing)
        .map(|every| {
            if mostly {
                format!("Fails {} of {}", row.failed, row.count)
            } else {
                format!("Fails 1 in {every}")
            }
        });
    let spiky_why = times(row.max_ms, mean)
        .filter(|_| spiky)
        .map(|worst| format!("Worst is {worst}\u{d7} the mean"));
    let kind = match row.kind.as_str() {
        "test" => Some(PerfChip::Test),
        "build" => Some(PerfChip::Build),
        "lint" => Some(PerfChip::Lint),
        _ => None,
    };

    marks(
        [failing_why, spiky_why],
        [
            failing.then_some(PerfChip::Failing),
            spiky.then_some(PerfChip::Spiky),
            kind,
        ],
    )
}

pub(crate) fn call(row: &PerfCall) -> PerfMarks {
    let tool = match row.tool.as_str() {
        "Bash" => Some(PerfChip::Bash),
        "REPL" => Some(PerfChip::Repl),
        _ => None,
    };

    marks(
        [
            why(row.failed, "Failed"),
            why(row.retried, "Retried"),
            why(row.slow, "Slow"),
            why(row.large, "Large output"),
        ],
        [
            row.slow.then_some(PerfChip::Slow),
            row.failed.then_some(PerfChip::Failed),
            row.retried.then_some(PerfChip::Retried),
            row.large.then_some(PerfChip::Large),
            tool,
        ],
    )
}

pub(crate) fn workspace(row: &PerfWorkspace) -> PerfMarks {
    let summary = &row.summary;
    let measured = summary.tokens.calls.get() > 0.0;
    let low_cache = measured
        && summary
            .tokens
            .hit_pct
            .is_some_and(|pct| pct.get() < LOW_CACHE_PCT);
    let full = measured && summary.tokens.peak_context.get() > CONTEXT_TOKENS;
    let blocked = summary.blocked_ms.get() > BLOCKED_MS;

    marks(
        [
            why(low_cache, "Low cache hits"),
            why(full, "Context above 140k"),
            why(blocked, "Waited on you over an hour"),
        ],
        [
            blocked.then_some(PerfChip::WaitedOnYou),
            low_cache.then_some(PerfChip::LowCacheHits),
            full.then_some(PerfChip::ContextFull),
        ],
    )
}

pub(crate) fn usage(row: &PerfUsage, now: i64) -> PerfMarks {
    let live = now.saturating_sub(row.last_at) < LIVE_MS;
    let over = |figure: Figure, limit: f64| live && figure.get() > limit;
    let heavy = over(row.last_mem_kb, OVER_MEMORY_KB);

    marks(
        [why(heavy, "Over 5 GB")],
        [
            over(row.last_cpu, BUSY_CPU_PCT).then_some(PerfChip::BusyNow),
            heavy.then_some(PerfChip::OverMemory),
        ],
    )
}

pub(crate) fn denial(row: &PerfDenial) -> PerfMarks {
    let chip = match row.source.as_str() {
        "guard" => Some(PerfChip::Guard),
        "permission" | "classifier" => Some(PerfChip::PermissionCheck),
        _ => None,
    };

    marks([why(row.count > 1, "Refused more than once")], [chip])
}

/// `now` is when the views were computed.
pub(crate) fn error(row: &PerfError, now: i64) -> PerfMarks {
    let recent = |at: i64| now.saturating_sub(at) < HOUR_MS;
    let new = recent(row.first_at);

    marks(
        [
            why(new, "New in the last hour"),
            why(row.count > RECURRING, "Keeps happening"),
        ],
        [
            new.then_some(PerfChip::New),
            recent(row.last_at).then_some(PerfChip::LastHour),
        ],
    )
}
