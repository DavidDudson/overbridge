//! The assertion-density gate (`overbridge check --assertions`).
//!
//! It reads a branch's diff and the new text of its test files, and finds tests that cannot fail,
//! coverage thresholds that went down and assertions that got weaker. The goldens in `tests/assertions/` are frozen.

mod blocks;
mod mask;
mod patterns;
mod rules;
mod run;

pub(crate) use run::{Deps, GateMode, Settings, run_assertions};

/// Which paths are tests, by the gate's patterns.
pub(crate) struct TestPaths(Patterns);

impl TestPaths {
    /// A test file or a file beside one in a test folder.
    pub(crate) fn support(&self, path: &str) -> bool {
        self.0.is_test_file(path) || self.0.rust_test.is_match(path)
    }

    /// A test file of code, which a runner can run.
    pub(crate) fn spec(&self, path: &str) -> bool {
        self.0.is_test_code(path)
    }
}

pub(crate) fn test_paths() -> Result<TestPaths, GateError> {
    Patterns::new(&[]).map(TestPaths)
}

#[cfg(test)]
mod tests;

use ob_diff::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};

use patterns::Patterns;
use rules::Reader;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    NoAssertions,
    ThresholdLowered,
    Weakened,
    Snapshot,
    TestHeavy,
    MockHeavy,
}

/// Whether a finding fails the run (under mode `fail`) or only warns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Severity {
    Fail,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) rule: Rule,
    pub(crate) severity: Severity,
    pub(crate) file: String,
    /// 1-based line in the new file, when the finding has one.
    pub(crate) line: Option<usize>,
    pub(crate) message: String,
}

/// Why the gate could not start.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GateError {
    /// A built-in pattern did not compile.
    #[error("assertion gate: the {name} pattern did not compile")]
    Pattern {
        name: &'static str,
        #[source]
        source: regress::Error,
    },
}

/// `text` of each line with strings and comments blanked, as one scan over the joined lines.
pub(crate) fn masked_lines<'src>(lines: impl Iterator<Item = &'src str>) -> Vec<String> {
    let joined = lines.collect::<Vec<_>>().join("\n");

    mask::mask(&joined).split('\n').map(str::to_owned).collect()
}

/// A new file git does not track yet, as a diff that adds every line.
#[must_use]
pub(crate) fn added_file(path: &str, text: &str) -> FileDiff {
    let mut rows: Vec<&str> = text.split('\n').collect();

    if rows.last() == Some(&"") {
        rows.pop();
    }
    let lines = rows
        .iter()
        .enumerate()
        .map(|(at, row)| DiffLine {
            kind: LineKind::Added,
            text: (*row).to_owned(),
            no: at.saturating_add(1),
            no_newline: false,
        })
        .collect();

    FileDiff {
        path: path.to_owned(),
        old_path: path.to_owned(),
        status: FileStatus::Added,
        similarity: None,
        mode_change: false,
        notes: Vec::new(),
        binary: false,
        hunks: vec![Hunk {
            header: String::new(),
            lines,
        }],
    }
}

/// Every finding for a branch's diff. Deleted files are not read.
///
/// # Errors
/// [`GateError::Pattern`] when a pattern does not compile.
pub(crate) fn find_problems(
    files: &[FileDiff],
    helpers: &[String],
    read: Reader<'_>,
) -> Result<Vec<Finding>, GateError> {
    let patterns = Patterns::new(helpers)?;
    let mut out = Vec::new();

    for file in files.iter().filter(|file| !file.binary) {
        let live = file.status != FileStatus::Deleted;
        let test = patterns.is_test_file(&file.path);

        // a deleted coverage config drops its thresholds; a deleted test has nothing to judge
        if patterns.is_coverage_file(&file.path) {
            out.extend(rules::thresholds_lowered(&patterns, file));
        }
        if live && test {
            out.extend(rules::no_assertions(&patterns, file, read));
            out.extend(rules::weakened(&patterns, file));
        }
        if live
            && (test || patterns.is_test_code(&file.path) || Patterns::is_snapshot_file(&file.path))
        {
            out.extend(rules::snapshots(&patterns, file));
            out.extend(rules::mock_heavy(&patterns, file));
        }
    }
    out.extend(rules::test_heavy(&patterns, files));

    Ok(out)
}

/// The text of the findings: one line per finding under a count.
#[must_use]
pub(crate) fn render_findings(findings: &[Finding], mode: GateMode) -> String {
    if findings.is_empty() {
        return "overbridge check --assertions: no assertion problems in the diff".to_owned();
    }
    let rows: Vec<String> = findings
        .iter()
        .map(|found| {
            let severity = match found.severity {
                Severity::Fail => "FAIL",
                Severity::Warn => "warn",
            };
            let line = found.line.map_or_else(String::new, |no| format!(":{no}"));

            format!("  {severity}  {}{line}  {}", found.file, found.message)
        })
        .collect();
    let note = if mode == GateMode::Warn {
        " (check-assertions.mode: warn, not failing)"
    } else {
        ""
    };
    let count = findings.len();
    let plural = if count == 1 { "" } else { "s" };

    format!(
        "overbridge check --assertions: {count} finding{plural}{note}\n{}",
        rows.join("\n")
    )
}

/// The exit code: only a `fail` finding under mode `fail` fails the run.
#[must_use]
pub(crate) fn exit_code_for(findings: &[Finding], mode: GateMode) -> i32 {
    let failing = findings
        .iter()
        .any(|found| found.severity == Severity::Fail);

    i32::from(mode == GateMode::Fail && failing)
}
