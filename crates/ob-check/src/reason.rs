//! Why a check failed, read from the end of its output. Only the category and a count leave here.

use ob_shellview::Vocabulary;
use std::{
    borrow::Cow,
    fs::File,
    io::{self, Read as _, Seek as _, SeekFrom},
    path::Path,
};

use ob_proto::history::{CommandClass, FailReason};

use crate::record::classify_command;
use ob_shellview::CheckKind;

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
const TESTS_FAILED: [&str; 4] = [
    "error: test failed",
    "error: test run failed",
    "test result: FAILED",
    "--- FAIL:",
];
/// How much of a `--changed` step's stdout file is read for its reason.
const STDOUT_BYTES: u64 = 64 * 1024;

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

/// `seen` behind the end of the stdout file a `--changed` step wrote, when it wrote one.
#[must_use]
pub fn with_stdout<'a>(stdout_file: Option<&Path>, seen: &'a str) -> Cow<'a, str> {
    stdout_file
        .and_then(|path| file_end(path).ok())
        .map_or(Cow::Borrowed(seen), |out| {
            Cow::Owned(format!("{out}\n{seen}"))
        })
}

fn file_end(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(STDOUT_BYTES)))?;
    let mut bytes = Vec::new();
    file.take(STDOUT_BYTES).read_to_end(&mut bytes)?;

    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

impl Failure {
    /// Without the count when only the kept tail was read and more than one test binary may have
    /// failed, since earlier summaries may be gone.
    #[must_use]
    pub fn from_tail(self, command: &str) -> Self {
        Self {
            failed_tests: self
                .failed_tests
                .filter(|_| !command.contains("--no-fail-fast")),
            ..self
        }
    }
}

/// The failure of `command`, which exited `code` with `output` (empty when none was captured).
#[must_use]
pub fn classify(
    command: &str,
    code: i32,
    output: &str,
    recipes: &[(String, CheckKind)],
    vocabulary: Vocabulary,
) -> Failure {
    // the shell's codes for a command it could not run
    if matches!(code, 126 | 127) {
        return FailReason::Environment.into();
    }
    if output.trim().is_empty() {
        // nothing to read: only the kind of command can still name the failure
        let named = by_class(command, recipes, vocabulary);

        return if named == FailReason::Unknown {
            FailReason::Empty.into()
        } else {
            named.into()
        };
    }
    let plain = ob_termtext::strip_ansi(output);
    let has = |marks: &[&str]| marks.iter().any(|mark| plain.contains(mark));
    let failed = failed_count(&plain);

    if failed.is_some() || has(&TESTS_FAILED) {
        return Failure {
            reason: FailReason::Test,
            failed_tests: failed,
        };
    }
    by_marks(&plain)
        .unwrap_or_else(|| by_class(command, recipes, vocabulary))
        .into()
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
fn by_class(command: &str, recipes: &[(String, CheckKind)], vocabulary: Vocabulary) -> FailReason {
    match classify_command(command, recipes, vocabulary) {
        CommandClass::Lint | CommandClass::Format => FailReason::Lint,
        CommandClass::Typecheck => FailReason::Compile,
        CommandClass::Budget => FailReason::Budget,
        CommandClass::Test
        | CommandClass::Deps
        | CommandClass::Visual
        | CommandClass::Docs
        | CommandClass::Codegen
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
    plain.lines().any(|line| {
        line.starts_with("FAIL ")
            && (line.contains("arch/budget.toml") || plain.contains("budget ("))
    })
}

/// The failed tests of every summary line. Nextest repeats each failure's own `test result:` line,
/// so its `Summary` lines are the whole count.
fn failed_count(plain: &str) -> Option<u64> {
    let total = |lines: &mut dyn Iterator<Item = &str>| {
        lines.filter_map(failed_in).reduce(u64::saturating_add)
    };
    // history reads the count as a u32, and drops a whole record that holds a larger one
    let most = u64::from(u32::MAX);

    total(
        &mut plain
            .lines()
            .filter(|line| line.trim_start().starts_with("Summary [")),
    )
    .or_else(|| total(&mut plain.lines()))
    .map(|count| count.min(most))
}

/// The failed tests a runner's summary line counts: cargo, nextest, vitest, jest, pytest, bun or
/// `node --test`.
fn failed_in(line: &str) -> Option<u64> {
    let line = line.trim();
    let words: Vec<&str> = line
        .split([' ', ';', ',', '|'])
        .filter(|word| !word.is_empty())
        .collect();

    if let [count, "fail"] | ["ℹ" | "#", "fail", count] = words.as_slice() {
        return count.parse().ok().filter(|count| *count > 0);
    }
    let summary = line.starts_with("test result: FAILED")
        || (line.starts_with("Summary [") && line.contains("tests run"))
        || line.starts_with("Tests ")
        || line.starts_with("Tests:")
        || (line.starts_with('=') && line.contains(" in "))
        || is_quiet_pytest(&words, line);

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

/// `pytest -q` ends `2 failed, 3 passed in 0.12s`, with no `=` bars.
fn is_quiet_pytest(words: &[&str], line: &str) -> bool {
    matches!(words, [count, "failed", ..] if count.parse::<u64>().is_ok())
        && line
            .rsplit_once(" in ")
            .is_some_and(|(_, time)| time.starts_with(|first: char| first.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    const WORDS: ob_shellview::Vocabulary = ob_provider_all::PROVIDERS.vocabulary();

    use ob_proto::history::FailReason::{
        self, Budget, Compile, Empty, Environment, Lint, Test, Unknown,
    };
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
    #[case::nextest_repeats_each_failure(
        "cargo nextest run",
        100,
        "test result: FAILED. 0 passed; 1 failed\ntest result: FAILED. 0 passed; 1 failed\n     Summary [   1.2s] 5 tests run: 3 passed, 2 failed, 0 skipped",
        Test,
        Some(2)
    )]
    #[case::nextest_summary_cut_off("cargo nextest run", 100, "error: test run failed", Test, None)]
    #[case::pytest_quiet("pytest -q", 1, "2 failed, 3 passed in 0.12s", Test, Some(2))]
    #[case::node("node --test", 1, "ℹ pass 2\nℹ fail 1", Test, Some(1))]
    #[case::node_tap("node --test", 1, "# fail 2", Test, Some(2))]
    #[case::budget_title_cut_off(
        "just rust-budget",
        1,
        "FAIL unique crates 101 is over the cap 100: raise max-unique-crates in arch/budget.toml",
        Budget,
        None
    )]
    #[case::count_past_history(
        "vitest run",
        1,
        "Tests: 4294967296 failed",
        Test,
        Some(4_294_967_295)
    )]
    #[case::not_captured("just lint", 1, "", Lint, None)]
    #[case::not_captured_other("just docs", 1, "", Empty, None)]
    #[case::not_captured_tests("cargo test", 101, "\n", Empty, None)]
    fn names_why_a_run_failed(
        #[case] command: &str,
        #[case] code: i32,
        #[case] output: &str,
        #[case] reason: FailReason,
        #[case] failed_tests: Option<u64>,
    ) {
        assert_eq!(
            classify(command, code, output, &[], WORDS),
            Failure {
                reason,
                failed_tests
            }
        );
    }

    #[rstest]
    #[case::fail_fast("cargo test", Some(2))]
    #[case::every_binary("cargo test --no-fail-fast", None)]
    fn a_tail_that_may_miss_summaries_gives_no_count(
        #[case] command: &str,
        #[case] failed_tests: Option<u64>,
    ) {
        let failure = classify(
            command,
            101,
            "test result: FAILED. 0 passed; 2 failed",
            &[],
            WORDS,
        );

        assert_eq!(failure.from_tail(command).failed_tests, failed_tests);
    }

    #[test]
    fn reads_the_stdout_file_of_a_step_with_its_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("out");
        std::fs::write(&file, "a.ts(1,1): error TS2322: no\n").unwrap();

        assert_eq!(
            super::with_stdout(Some(&file), "warning"),
            "a.ts(1,1): error TS2322: no\n\nwarning"
        );
        assert_eq!(super::with_stdout(None, "warning"), "warning");
    }
}
