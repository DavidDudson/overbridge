//! Test and lint counts read from a tool's own summary lines.

use std::sync::LazyLock;

use ob_proto::history::CheckCounts;
use ob_shellview::js;
use ob_termtext::strip_ansi;
use regress::Regex;
use serde_json::{Map, Number};

static LIBTEST: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;(?:.*finished in ([\d.]+)s)?",
        "",
    )
});
static NEXTEST: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^Summary \[\s*([\d.]+)s\] .*tests? run: (.*)$", ""));
static VITEST: LazyLock<Regex> = LazyLock::new(|| js::re(r"^Tests\s+(\d+ .*)\(\d+\)$", ""));
static VITEST_TIME: LazyLock<Regex> = LazyLock::new(|| js::re(r"^Duration\s+([\d.]+)(ms|s)\b", ""));
static JEST: LazyLock<Regex> = LazyLock::new(|| js::re(r"^Tests:\s+(.*\d+ total)$", ""));
static JEST_TIME: LazyLock<Regex> = LazyLock::new(|| js::re(r"^Time:\s+([\d.]+)\s*(ms|s)\b", ""));
static PYTEST: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^(?:=+ )?(\d+ (?:passed|failed|skipped|errors?|warnings?|deselected|xfailed|xpassed)\b.*?) in ([\d.]+)(s)\b",
        "",
    )
});
static BUN: LazyLock<Regex> = LazyLock::new(|| js::re(r"^(\d+) (pass|fail|skip)$", ""));
static BUN_TIME: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^Ran \d+ tests? across .*\[([\d.]+)(ms|s)\]$", ""));
static RUSTC_WARNINGS: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^warning: .* generated (\d+) warnings?\b(?: \((\d+) duplicates?\))?",
        "",
    )
});
static RUSTC_ERRORS: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"^error: could not compile .* due to (\d+) previous errors?\b",
        "",
    )
});
static ESLINT: LazyLock<Regex> =
    LazyLock::new(|| js::re(r"^✖ \d+ problems? \((\d+) errors?, (\d+) warnings?\)", ""));
static TALLY: LazyLock<Regex> = LazyLock::new(|| {
    js::re(
        r"(\d+) (passed|failed|timed out|exec failed|skipped|ignored|todo|errors?|warnings?)\b",
        "g",
    )
});

/// Which summary formats a tool prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Libtest,
    Nextest,
    Rustc,
    Vitest,
    Jest,
    Pytest,
    Bun,
    Eslint,
}

const ALL: [Format; 8] = [
    Format::Libtest,
    Format::Nextest,
    Format::Rustc,
    Format::Vitest,
    Format::Jest,
    Format::Pytest,
    Format::Bun,
    Format::Eslint,
];

/// A runner (`just`, `nx`, a package script) may run any of them.
fn formats(tool: &str) -> &'static [Format] {
    match tool {
        "cargo test" => &[Format::Libtest, Format::Rustc],
        "cargo nextest" => &[Format::Nextest, Format::Rustc],
        "cargo clippy" | "cargo build" | "cargo check" => &[Format::Rustc],
        "vitest" => &[Format::Vitest],
        "jest" => &[Format::Jest],
        "pytest" => &[Format::Pytest],
        "bun test" => &[Format::Bun],
        "eslint" => &[Format::Eslint],
        _ => &ALL,
    }
}

/// What one line adds.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    passed: Option<u64>,
    failed: Option<u64>,
    skipped: Option<u64>,
    errors: Option<u64>,
    warnings: Option<u64>,
    tool_ms: Option<u64>,
}

const fn add(lhs: Option<u64>, rhs: Option<u64>) -> Option<u64> {
    match (lhs, rhs) {
        (Some(lhs), Some(rhs)) => Some(lhs.saturating_add(rhs)),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => None,
    }
}

impl Tally {
    const fn plus(self, other: Self) -> Self {
        Self {
            passed: add(self.passed, other.passed),
            failed: add(self.failed, other.failed),
            skipped: add(self.skipped, other.skipped),
            errors: add(self.errors, other.errors),
            warnings: add(self.warnings, other.warnings),
            tool_ms: add(self.tool_ms, other.tool_ms),
        }
    }

    /// The `N passed, M failed` words of a summary; a count it leaves out is 0 failed and skipped.
    fn listed(text: &str) -> Self {
        TALLY.find_iter(text).fold(
            Self {
                passed: Some(0),
                failed: Some(0),
                skipped: Some(0),
                ..Self::default()
            },
            |sum, found| {
                let group = |at: usize| found.group(at).and_then(|range| text.get(range));
                let count = group(1).and_then(|digits| digits.parse().ok());

                sum.plus(match group(2) {
                    Some("passed") => Self {
                        passed: count,
                        ..Self::default()
                    },
                    Some("failed" | "timed out" | "exec failed") => Self {
                        failed: count,
                        ..Self::default()
                    },
                    Some("skipped" | "ignored" | "todo") => Self {
                        skipped: count,
                        ..Self::default()
                    },
                    Some("error" | "errors") => Self {
                        errors: count,
                        ..Self::default()
                    },
                    _ => Self {
                        warnings: count,
                        ..Self::default()
                    },
                })
            },
        )
    }
}

fn groups<'a>(regex: &Regex, line: &'a str) -> Option<impl Fn(usize) -> Option<&'a str>> {
    let found = regex.find(line)?;

    Some(move |at: usize| found.group(at).and_then(|range| line.get(range)))
}

fn number(text: Option<&str>) -> Option<u64> {
    text.and_then(|digits| digits.parse().ok())
}

/// `1.234` in `s` or `ms`, as whole milliseconds.
fn millis(value: Option<&str>, unit: &str) -> Option<u64> {
    let (whole, fraction) = value?.split_once('.').unwrap_or((value?, ""));
    let whole: u64 = whole.parse().ok()?;
    let thousandths: u64 = format!("{fraction:0<3}").get(..3)?.parse().ok()?;

    Some(match unit {
        "ms" => whole,
        _ => whole.saturating_mul(1_000).saturating_add(thousandths),
    })
}

fn read(format: Format, line: &str) -> Option<Tally> {
    let time = |regex: &Regex| {
        let group = groups(regex, line)?;

        Some(Tally {
            tool_ms: millis(group(1), group(2)?),
            ..Tally::default()
        })
    };

    match format {
        Format::Libtest => groups(&LIBTEST, line).map(|group| Tally {
            passed: number(group(1)),
            failed: number(group(2)),
            skipped: number(group(3)),
            tool_ms: millis(group(4), "s"),
            ..Tally::default()
        }),
        Format::Nextest => groups(&NEXTEST, line).map(|group| Tally {
            tool_ms: millis(group(1), "s"),
            ..Tally::listed(group(2).unwrap_or_default())
        }),
        Format::Rustc => groups(&RUSTC_WARNINGS, line)
            .map(|group| Tally {
                warnings: number(group(1))
                    .map(|all| all.saturating_sub(number(group(2)).unwrap_or(0))),
                ..Tally::default()
            })
            .or_else(|| {
                groups(&RUSTC_ERRORS, line).map(|group| Tally {
                    errors: number(group(1)),
                    ..Tally::default()
                })
            }),
        Format::Vitest => groups(&VITEST, line)
            .map(|group| Tally::listed(group(1).unwrap_or_default()))
            .or_else(|| time(&VITEST_TIME)),
        Format::Jest => groups(&JEST, line)
            .map(|group| Tally::listed(group(1).unwrap_or_default()))
            .or_else(|| time(&JEST_TIME)),
        Format::Pytest => groups(&PYTEST, line).map(|group| Tally {
            tool_ms: millis(group(2), "s"),
            ..Tally::listed(group(1).unwrap_or_default())
        }),
        Format::Bun => groups(&BUN, line)
            .map(|group| {
                let count = number(group(1));
                let only = |word| (group(2) == Some(word)).then_some(count).flatten();

                Tally {
                    passed: only("pass"),
                    failed: only("fail"),
                    skipped: only("skip"),
                    ..Tally::default()
                }
            })
            .or_else(|| time(&BUN_TIME)),
        Format::Eslint => groups(&ESLINT, line).map(|group| Tally {
            errors: number(group(1)),
            warnings: number(group(2)),
            ..Tally::default()
        }),
    }
}

/// The counts in `output`, summed over every summary line `tool` prints; none without one.
#[must_use]
pub(crate) fn counts_of(tool: &str, output: &str) -> Option<CheckCounts> {
    let formats = formats(tool);
    let text = strip_ansi(output);
    // nextest echoes a failed test's own libtest summary, which would count it again
    let nextest = formats.contains(&Format::Nextest)
        && text.lines().any(|line| NEXTEST.find(line.trim()).is_some());
    let formats: Vec<Format> = formats
        .iter()
        .copied()
        .filter(|format| !(nextest && *format == Format::Libtest))
        .collect();
    let total = text
        .lines()
        .filter_map(|line| {
            let line = line.trim();

            formats.iter().find_map(|format| read(*format, line))
        })
        .reduce(Tally::plus)?;

    Some(CheckCounts {
        passed: total.passed,
        failed: total.failed,
        skipped: total.skipped,
        errors: total.errors,
        warnings: total.warnings,
        tool_ms: total.tool_ms.map(Number::from),
        extra: Map::new(),
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    type Want = [Option<u64>; 6];

    #[rstest]
    #[case::libtest_binaries(
        "cargo test",
        "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.50s\ntest result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.25s",
        [Some(5), Some(1), Some(1), None, None, Some(1750)]
    )]
    #[case::nextest(
        "cargo nextest",
        "     Summary [   1.204s] 6 tests run: 5 passed (1 slow), 1 failed, 2 skipped",
        [Some(5), Some(1), Some(2), None, None, Some(1204)]
    )]
    #[case::clippy(
        "cargo clippy",
        "warning: `a` (lib) generated 3 warnings\nerror: could not compile `b` (lib) due to 2 previous errors",
        [None, None, None, Some(2), Some(3), None]
    )]
    #[case::clippy_duplicates(
        "cargo clippy",
        "warning: `a` (lib) generated 3 warnings\nwarning: `a` (lib test) generated 3 warnings (3 duplicates)",
        [None, None, None, None, Some(3), None]
    )]
    #[case::nextest_timeout(
        "cargo nextest",
        "Summary [ 60.1s] 6 tests run: 5 passed, 1 timed out, 0 skipped",
        [Some(5), Some(1), Some(0), None, None, Some(60100)]
    )]
    #[case::nextest_under_a_runner(
        "just rs-test",
        "test result: FAILED. 0 passed; 1 failed; 0 ignored;\nSummary [ 1s] 2 tests run: 1 passed, 1 failed, 0 skipped",
        [Some(1), Some(1), Some(0), None, None, Some(1000)]
    )]
    #[case::vitest(
        "vitest",
        " \u{1b}[2m     Tests \u{1b}[22m 1 failed | 3 passed (4)\n   Duration  1.23s (transform 1ms)",
        [Some(3), Some(1), Some(0), None, None, Some(1230)]
    )]
    #[case::jest(
        "jest",
        "Tests:       1 failed, 1 skipped, 3 passed, 5 total\nTime:        2 s",
        [Some(3), Some(1), Some(1), None, None, Some(2000)]
    )]
    #[case::pytest(
        "pytest",
        "===== 3 passed, 1 failed in 0.12s =====",
        [Some(3), Some(1), Some(0), None, None, Some(120)]
    )]
    #[case::bun(
        "bun test",
        " 3 pass\n 1 fail\nRan 4 tests across 1 file. [12.00ms]",
        [Some(3), Some(1), None, None, None, Some(12)]
    )]
    #[case::eslint_under_a_script(
        "pnpm lint",
        "✖ 5 problems (2 errors, 3 warnings)",
        [None, None, None, Some(2), Some(3), None]
    )]
    fn sums_a_tools_summaries(#[case] tool: &str, #[case] output: &str, #[case] want: Want) {
        let got = counts_of(tool, output).map(|counts| {
            [
                counts.passed,
                counts.failed,
                counts.skipped,
                counts.errors,
                counts.warnings,
                counts.tool_ms.and_then(|ms| ms.as_u64()),
            ]
        });

        assert_eq!(got, Some(want));
    }

    #[rstest]
    #[case::no_summary("cargo test", "running 3 tests")]
    #[case::another_tools_line("cargo test", "✖ 5 problems (2 errors, 3 warnings)")]
    fn reads_nothing_without_its_own_summary(#[case] tool: &str, #[case] output: &str) {
        assert_eq!(counts_of(tool, output), None);
    }
}
