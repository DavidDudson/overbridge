//! Why a check failed, read from the end of its output. Only the category and a count leave here.

use ob_proto::history::{CommandClass, FailReason};

use crate::record::classify_command;

const ENVIRONMENT: [&str; 8] = [
    "No space left on device",
    "ENOSPC",
    "Could not resolve host",
    "Temporary failure in name resolution",
    "Network is unreachable",
    "EAI_AGAIN",
    "getaddrinfo ENOTFOUND",
    "failed to download",
];
const BUDGET: [&str; 3] = [
    "exceeded maximum budget",
    "does not meet global threshold",
    "Coverage threshold",
];
const LINT: [&str; 5] = [
    "rust-clippy",
    "-D clippy::",
    "`-D warnings`",
    "[warn] Code style issues",
    "Diff in ",
];
const COMPILE: [&str; 3] = ["error: could not compile", "error[E", "error TS"];
const MISSING_TOOL: [&str; 2] = ["command not found", "not found in PATH"];
const TESTS_FAILED: [&str; 3] = ["error: test failed", "test result: FAILED", "--- FAIL:"];

/// What a failed run is recorded as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: FailReason,
    pub failed_tests: Option<u64>,
}

impl From<FailReason> for Failure {
    fn from(reason: FailReason) -> Self {
        Self {
            reason,
            failed_tests: None,
        }
    }
}

/// The failure of `command`, which exited `code` with `output` (empty when none was captured).
#[must_use]
pub fn classify(command: &str, code: i32, output: &str) -> Failure {
    // the shell's codes for a command it could not run
    if matches!(code, 126 | 127) {
        return FailReason::Environment.into();
    }
    if output.is_empty() {
        return FailReason::Unknown.into();
    }
    let plain = ob_termtext::strip_ansi(output);
    let has = |marks: &[&str]| marks.iter().any(|mark| plain.contains(mark));
    let failed = plain
        .lines()
        .filter_map(failed_in)
        .reduce(u64::saturating_add);

    if failed.is_some() || has(&TESTS_FAILED) {
        return Failure {
            reason: FailReason::Test,
            failed_tests: failed,
        };
    }
    by_marks(&plain).unwrap_or_else(|| by_class(command)).into()
}

/// The reason the output's own wording gives, for a run with no failed test.
fn by_marks(plain: &str) -> Option<FailReason> {
    let has = |marks: &[&str]| marks.iter().any(|mark| plain.contains(mark));
    let lint = (has(&LINT) || plain.lines().any(is_eslint_total)) && !plain.contains("error[E");

    match () {
        () if has(&ENVIRONMENT) => Some(FailReason::Environment),
        () if has(&BUDGET) || is_budget_gate(plain) => Some(FailReason::Budget),
        () if lint => Some(FailReason::Lint),
        () if has(&COMPILE) => Some(FailReason::Compile),
        () if has(&MISSING_TOOL) => Some(FailReason::Environment),
        () => None,
    }
}

/// What a failure of this kind of command is when its output says nothing.
fn by_class(command: &str) -> FailReason {
    match classify_command(command) {
        CommandClass::Lint | CommandClass::Format => FailReason::Lint,
        CommandClass::Typecheck => FailReason::Compile,
        CommandClass::Test
        | CommandClass::Build
        | CommandClass::Git
        | CommandClass::Other
        | CommandClass::Unrecognized(_) => FailReason::Unknown,
    }
}

fn is_eslint_total(line: &str) -> bool {
    line.trim_start().starts_with('✖') && line.contains("problem")
}

/// `cargo xtask budget`'s report: a `budget (…)` title over `FAIL` lines.
fn is_budget_gate(plain: &str) -> bool {
    plain.contains("budget (") && plain.lines().any(|line| line.starts_with("FAIL "))
}

/// The failed tests a runner's summary line counts: cargo, nextest, vitest, jest, pytest or bun.
fn failed_in(line: &str) -> Option<u64> {
    let line = line.trim();
    let words: Vec<&str> = line
        .split([' ', ';', ',', '|'])
        .filter(|word| !word.is_empty())
        .collect();

    if let [count, "fail"] = words.as_slice() {
        return count.parse().ok().filter(|count| *count > 0);
    }
    let summary = line.starts_with("test result: FAILED")
        || (line.starts_with("Summary [") && line.contains("tests run"))
        || line.starts_with("Tests ")
        || line.starts_with("Tests:")
        || (line.starts_with('=') && line.contains(" in "));

    summary
        .then(|| {
            words.windows(2).find_map(|pair| match pair {
                [count, "failed"] => count.parse().ok(),
                _ => None,
            })
        })
        .flatten()
        .filter(|count| *count > 0)
}

#[cfg(test)]
mod tests {
    use ob_proto::history::FailReason::{self, Budget, Compile, Environment, Lint, Test, Unknown};
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Failure, classify};

    #[rstest]
    #[case::cargo_tests(
        "cargo test",
        101,
        "test result: FAILED. 4 passed; 2 failed; 0 ignored\ntest result: FAILED. 1 passed; 1 failed\nerror: test failed, to rerun pass `--lib`",
        Test,
        Some(3)
    )]
    #[case::nextest(
        "cargo nextest run",
        100,
        "     Summary [   1.2s] 5 tests run: 3 passed, 2 failed, 0 skipped",
        Test,
        Some(2)
    )]
    #[case::vitest(
        "vitest run",
        1,
        "      Tests  \u{1b}[31m2 failed\u{1b}[0m | 3 passed (5)",
        Test,
        Some(2)
    )]
    #[case::jest("jest", 1, "Tests:       1 failed, 3 passed, 4 total", Test, Some(1))]
    #[case::pytest("pytest", 1, "===== 2 failed, 3 passed in 0.12s =====", Test, Some(2))]
    #[case::bun("bun test", 1, " 2 pass\n 1 fail", Test, Some(1))]
    #[case::uncounted(
        "just check",
        1,
        "error: test failed, to rerun pass `--lib`",
        Test,
        None
    )]
    #[case::rustc(
        "cargo test",
        101,
        "error[E0308]: mismatched types\nerror: could not compile `a`",
        Compile,
        None
    )]
    #[case::tsc("nx build a", 2, "a.ts(1,1): error TS2322: no", Compile, None)]
    #[case::typecheck_by_class("mypy .", 1, "Found 1 error in 1 file", Compile, None)]
    #[case::clippy(
        "just check",
        101,
        "= note: `-D warnings`\nerror: could not compile `a`",
        Lint,
        None
    )]
    #[case::eslint("nx run a:check", 1, "✖ 3 problems (3 errors, 0 warnings)", Lint, None)]
    #[case::lint_by_class("just lint", 1, "a.nix:3 unused binding", Lint, None)]
    #[case::budget(
        "just rust-budget",
        1,
        "budget (enforce)\nFAIL ob: 3 over",
        Budget,
        None
    )]
    #[case::coverage(
        "vitest run",
        1,
        "ERROR: Coverage threshold for lines (80%) not met",
        Budget,
        None
    )]
    #[case::disk(
        "cargo build",
        101,
        "No space left on device\nerror: could not compile `a`",
        Environment,
        None
    )]
    #[case::shell_missing("nope", 127, "", Environment, None)]
    #[case::missing_tool(
        "just docs",
        1,
        "sh: line 1: mdbook: command not found",
        Environment,
        None
    )]
    #[case::nothing_known("just docs", 2, "boom", Unknown, None)]
    #[case::not_captured("just lint", 1, "", Unknown, None)]
    fn names_why_a_run_failed(
        #[case] command: &str,
        #[case] code: i32,
        #[case] output: &str,
        #[case] reason: FailReason,
        #[case] failed_tests: Option<u64>,
    ) {
        assert_eq!(
            classify(command, code, output),
            Failure {
                reason,
                failed_tests
            }
        );
    }
}
