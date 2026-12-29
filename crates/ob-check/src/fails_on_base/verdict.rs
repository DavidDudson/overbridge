//! Whether the two runs of a spec prove that it fails without the fix. Pure.

use ob_termtext::strip_ansi;

/// Output that says a test ran and failed, one pattern per runner: cargo, vitest and jest, pytest, bun.
const TEST_FAILED: [&str; 5] = [
    r"test result: FAILED",
    r"(?:^|\n)\s*Tests:?\s+[1-9]\d* failed",
    r"=+ [^\n]*\b[1-9]\d* failed\b",
    r"(?:^|\n)[1-9]\d* failed\b[^\n]* in [\d.]+s",
    r"(?:^|\n)\s*[1-9]\d* fail(?:\n|$)",
];

/// Output that says the run broke before or around its tests: a compile error, a missing module or file.
const BROKEN: [&str; 12] = [
    r"ENOENT",
    r"No such file or directory",
    r"ModuleNotFoundError",
    r"ImportError",
    r"could not compile",
    r"error\[E\d+\]",
    r"Cannot find (?:module|package)",
    r"Failed to (?:resolve import|load url)",
    r"does not provide an export named",
    r"Test suite failed to run",
    r"ERROR collecting",
    r"SyntaxError:",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Proven,
    FailsOnBranch,
    PassesOnBase,
    /// The base run broke; holds the text that says so.
    BrokenOnBase,
    /// The base run failed and no runner's failed-test line was found.
    NoTestFailed,
}

impl Verdict {
    pub(super) const fn reason(self) -> &'static str {
        match self {
            Self::Proven => "passes on the branch and fails on the base code",
            Self::FailsOnBranch => "fails on the branch",
            Self::PassesOnBase => "also passes on the base code",
            Self::BrokenOnBase => {
                "the base run broke (compile error, missing module or file), so no test proved anything"
            }
            Self::NoTestFailed => {
                "the base run failed with no failed test in its output (cargo, vitest, jest, pytest, bun test)"
            }
        }
    }
}

fn found(patterns: &[&str], text: &str) -> bool {
    patterns
        .iter()
        .filter_map(|source| regress::Regex::new(source).ok())
        .any(|pattern| pattern.find(text).is_some())
}

/// Judge the base run of a spec that passed on the branch.
pub(super) fn base_verdict(passed: bool, output: &str) -> Verdict {
    if passed {
        return Verdict::PassesOnBase;
    }
    let text = strip_ansi(output);

    match (found(&BROKEN, &text), found(&TEST_FAILED, &text)) {
        (true, _) => Verdict::BrokenOnBase,
        (false, true) => Verdict::Proven,
        (false, false) => Verdict::NoTestFailed,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Verdict, base_verdict};

    #[rstest]
    #[case::cargo(
        "test a ... FAILED\ntest result: FAILED. 0 passed; 1 failed",
        Verdict::Proven
    )]
    #[case::vitest(
        " Test Files  1 failed (1)\n      Tests  1 failed | 2 passed (3)\n",
        Verdict::Proven
    )]
    #[case::vitest_colour(
        "\u{1b}[2m      Tests \u{1b}[22m \u{1b}[31m1 failed\u{1b}[39m\n",
        Verdict::Proven
    )]
    #[case::jest("Tests:       1 failed, 1 total\n", Verdict::Proven)]
    #[case::pytest("===== 1 failed, 2 passed in 0.1s =====", Verdict::Proven)]
    #[case::pytest_quiet("1 failed, 2 passed in 0.10s", Verdict::Proven)]
    #[case::missing_fixture("ENOENT: no such file\nTests:       1 failed", Verdict::BrokenOnBase)]
    #[case::python_import(
        "ModuleNotFoundError: x\n=== 1 failed in 1s ===",
        Verdict::BrokenOnBase
    )]
    #[case::bun(" 0 pass\n 1 fail\n", Verdict::Proven)]
    #[case::cargo_compile(
        "error[E0425]: cannot find function\nerror: could not compile `a`",
        Verdict::BrokenOnBase
    )]
    #[case::vitest_import(
        "Error: Failed to resolve import \"./fix\"\n      Tests  no tests\n",
        Verdict::BrokenOnBase
    )]
    #[case::jest_suite(
        "Test suite failed to run\nTests:       0 total",
        Verdict::BrokenOnBase
    )]
    #[case::one_suite_broke(
        "Cannot find module './x'\nTests:       1 failed, 1 total",
        Verdict::BrokenOnBase
    )]
    #[case::pytest_collect("ERROR collecting tests/test_a.py", Verdict::BrokenOnBase)]
    #[case::missing_program("sh: vitest: not found", Verdict::NoTestFailed)]
    #[case::no_file("No test files found, exiting with code 1", Verdict::NoTestFailed)]
    fn failed_base_runs(#[case] output: &str, #[case] expected: Verdict) {
        assert_eq!(base_verdict(false, output), expected);
    }

    #[test]
    fn a_passing_base_run_is_never_proof() {
        assert_eq!(base_verdict(true, "Tests  1 failed"), Verdict::PassesOnBase);
    }
}
