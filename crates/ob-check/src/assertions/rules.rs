//! The findings of the assertion gate: tests that cannot fail, coverage thresholds that went down, assertions that got weaker.

use ob_diff::{DiffLine, FileDiff, FileStatus, LineKind};

use super::blocks::{count_assertions, test_blocks};
use super::masked_lines;
use super::patterns::Patterns;
use super::{Finding, Rule, Severity};

/// The new text of a file by path (only test files are read).
pub(super) type Reader<'src> = &'src dyn Fn(&str) -> Option<String>;

/// A file that adds this many mock lines or more, and more mocks than assertions, checks the mocks, not the code.
const MOCK_FLOOR: usize = 8;
/// A branch's added test lines above this, and above twice its added source lines, is a test-heavy diff.
const TEST_LINE_FLOOR: usize = 60;
const TEST_TO_SOURCE: usize = 2;

fn added_lines(file: &FileDiff) -> Vec<&DiffLine> {
    lines_of(file, LineKind::Added)
}

fn removed_lines(file: &FileDiff) -> Vec<&DiffLine> {
    lines_of(file, LineKind::Removed)
}

fn lines_of(file: &FileDiff, kind: LineKind) -> Vec<&DiffLine> {
    file.hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| line.kind == kind)
        .collect()
}

fn finding(
    rule: Rule,
    severity: Severity,
    file: &FileDiff,
    line: Option<usize>,
    message: String,
) -> Finding {
    Finding {
        rule,
        severity,
        file: file.path.clone(),
        line,
        message,
    }
}

/// Tests an added line touches that hold no assertion.
pub(super) fn no_assertions(
    patterns: &Patterns,
    file: &FileDiff,
    read: Reader<'_>,
) -> Vec<Finding> {
    let Some(src) = read(&file.path) else {
        return vec![finding(
            Rule::NoAssertions,
            Severity::Warn,
            file,
            None,
            "could not read this changed test file, so it was not checked".to_owned(),
        )];
    };
    let added: Vec<usize> = added_lines(file).iter().map(|line| line.no).collect();

    if added.is_empty() {
        return Vec::new();
    }

    test_blocks(patterns, &src)
        .into_iter()
        .filter(|block| {
            added
                .iter()
                .any(|no| (block.start_line..=block.end_line).contains(no))
        })
        .filter(|block| count_assertions(patterns, &block.body) == 0)
        .map(|block| {
            finding(
                Rule::NoAssertions,
                Severity::Fail,
                file,
                Some(block.start_line),
                format!(
                    "test \"{}\" has no assertion, so it cannot fail",
                    block.name
                ),
            )
        })
        .collect()
}

/// Coverage numbers by key, in the order the keys first appear, each list ascending.
fn thresholds_of(patterns: &Patterns, lines: &[&DiffLine]) -> Vec<(String, Vec<f64>)> {
    let mut by: Vec<(String, Vec<f64>)> = Vec::new();

    for line in lines {
        for found in patterns.threshold.find_iter(&line.text) {
            let key = found
                .group(1)
                .and_then(|range| line.text.get(range))
                .map(|word| {
                    word.strip_suffix("es")
                        .or_else(|| word.strip_suffix('s'))
                        .unwrap_or(word)
                });
            let value = found
                .group(2)
                .and_then(|range| line.text.get(range))
                .and_then(|text| text.parse::<f64>().ok());

            if let (Some(key), Some(value)) = (key, value) {
                match by.iter_mut().find(|(name, _)| name == key) {
                    Some((_, values)) => values.push(value),
                    None => by.push((key.to_owned(), vec![value])),
                }
            }
        }
    }
    for (_, values) in &mut by {
        values.sort_by(f64::total_cmp);
    }

    by
}

/// Whether some old value has no new value at least as high to stand for it (a value that moved within the file still counts as kept).
fn unmatched(was: &[f64], now: &[f64]) -> bool {
    let mut free = now.to_vec();
    let mut old = was.to_vec();
    old.sort_by(|left, right| right.total_cmp(left));

    old.iter().any(|value| {
        free.iter()
            .position(|cand| cand >= value)
            .map(|at| free.remove(at))
            .is_none()
    })
}

fn numbers(values: &[f64]) -> String {
    values
        .iter()
        .map(f64::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Coverage thresholds a changed config file lowered or removed.
pub(super) fn thresholds_lowered(patterns: &Patterns, file: &FileDiff) -> Vec<Finding> {
    let before = thresholds_of(patterns, &removed_lines(file));
    let after = thresholds_of(patterns, &added_lines(file));
    let line = added_lines(file).first().map(|first| first.no);

    before
        .iter()
        .filter_map(|(key, was)| {
            let now = after
                .iter()
                .find(|(name, _)| name == key)
                .map_or(&[][..], |(_, values)| values.as_slice());

            unmatched(was, now).then(|| {
                let shown = if now.is_empty() {
                    "none".to_owned()
                } else {
                    numbers(now)
                };

                finding(
                    Rule::ThresholdLowered,
                    Severity::Fail,
                    file,
                    line,
                    format!(
                        "coverage threshold \"{key}\" lowered or removed (was {}, now {shown})",
                        numbers(was)
                    ),
                )
            })
        })
        .collect()
}

fn count_in(lines: &[&DiffLine], regex: &regress::Regex) -> usize {
    lines
        .iter()
        .map(|line| Patterns::count(regex, &line.text))
        .sum()
}

/// The lines that skip a test or turn it into a todo.
fn marked<'diff>(patterns: &Patterns, lines: &[&'diff DiffLine]) -> Vec<&'diff DiffLine> {
    lines
        .iter()
        .filter(|row| patterns.skip_mark.find(&row.text).is_some())
        .copied()
        .collect()
}

/// Tests skipped, strong matchers swapped for weak ones, and assertions removed.
pub(super) fn weakened(patterns: &Patterns, file: &FileDiff) -> Vec<Finding> {
    let added = added_lines(file);
    let removed = removed_lines(file);
    let line = added.first().map(|first| first.no);
    let skips = marked(patterns, &added);
    let mut out = Vec::new();

    if let Some(first) = skips
        .first()
        .filter(|_| skips.len() > marked(patterns, &removed).len())
    {
        out.push(finding(
            Rule::Weakened,
            Severity::Warn,
            file,
            Some(first.no),
            "a test was skipped or turned into a todo".to_owned(),
        ));
    }
    if count_in(&added, &patterns.weak) > count_in(&removed, &patterns.weak)
        && count_in(&removed, &patterns.strong) > count_in(&added, &patterns.strong)
    {
        out.push(finding(
            Rule::Weakened,
            Severity::Warn,
            file,
            line,
            "a strong matcher (toBe, toEqual, ...) was swapped for a weak one (toBeTruthy, toBeDefined, ...)".to_owned(),
        ));
    }
    let lost = count_in(&removed, &patterns.any_assert)
        .saturating_sub(count_in(&added, &patterns.any_assert));

    if lost > 0 {
        let plural = if lost == 1 { "" } else { "s" };

        out.push(finding(
            Rule::Weakened,
            Severity::Warn,
            file,
            line,
            format!("net {lost} fewer assertion{plural} in this file"),
        ));
    }

    out
}

/// Added lines with strings and comments blanked, so a snapshot or mock named in a comment or a string is not counted.
fn code_added(file: &FileDiff) -> Vec<(usize, String)> {
    let added = added_lines(file);
    let masked = masked_lines(added.iter().map(|line| line.text.as_str()));

    added.iter().map(|line| line.no).zip(masked).collect()
}

/// Tests that compare against a stored blob: they pass by construction and break on any change, so they pin the implementation.
pub(super) fn snapshots(patterns: &Patterns, file: &FileDiff) -> Vec<Finding> {
    let added = code_added(file);
    let first = |regex: &regress::Regex| {
        added
            .iter()
            .find(|(_, text)| regex.find(text).is_some())
            .map(|(no, _)| *no)
    };
    let mut out = Vec::new();

    if file.status == FileStatus::Added && Patterns::is_snapshot_file(&file.path) {
        out.push(finding(
            Rule::Snapshot,
            Severity::Fail,
            file,
            None,
            "new snapshot file. Assert the observable values with literals instead".to_owned(),
        ));
    }
    if let Some(no) = first(&patterns.snapshot) {
        out.push(finding(
            Rule::Snapshot,
            Severity::Fail,
            file,
            Some(no),
            "a snapshot assertion was added. Assert the observable values with literals instead"
                .to_owned(),
        ));
    }
    if let Some(no) = first(&patterns.inline_snapshot) {
        out.push(finding(
            Rule::Snapshot,
            Severity::Warn,
            file,
            Some(no),
            "an inline snapshot was added. Keep it small (under 10 lines) or assert literals"
                .to_owned(),
        ));
    }

    out
}

/// Files that add more mock lines than assertions.
pub(super) fn mock_heavy(patterns: &Patterns, file: &FileDiff) -> Vec<Finding> {
    let added = code_added(file);
    let mocks: Vec<usize> = added
        .iter()
        .filter(|(_, text)| patterns.mock.find(text).is_some())
        .map(|(no, _)| *no)
        .collect();
    let asserts: usize = added
        .iter()
        .map(|(_, text)| {
            count_assertions(patterns, text)
                .saturating_add(Patterns::count(&patterns.assert_rust, text))
        })
        .sum();

    match mocks.first() {
        Some(first) if mocks.len() >= MOCK_FLOOR && mocks.len() > asserts => vec![finding(
            Rule::MockHeavy,
            Severity::Warn,
            file,
            Some(*first),
            format!(
                "{} mock lines against {asserts} assertions added. Inject a fake, or test one layer up",
                mocks.len()
            ),
        )],
        _ => Vec::new(),
    }
}

/// A diff that adds far more test lines than source lines.
pub(super) fn test_heavy(patterns: &Patterns, files: &[FileDiff]) -> Vec<Finding> {
    let live: Vec<&FileDiff> = files
        .iter()
        .filter(|file| {
            !file.binary && file.status != FileStatus::Deleted && patterns.is_code_file(&file.path)
        })
        .collect();
    let added = |keep: bool| -> usize {
        live.iter()
            .filter(|file| patterns.is_test_code(&file.path) == keep)
            .map(|file| added_lines(file).len())
            .sum()
    };
    let (tests, source) = (added(true), added(false));

    if tests <= TEST_LINE_FLOOR || tests <= TEST_TO_SOURCE.saturating_mul(source) {
        return Vec::new();
    }

    vec![Finding {
        rule: Rule::TestHeavy,
        severity: Severity::Warn,
        file: "(diff)".to_owned(),
        line: None,
        message: format!(
            "{tests} test lines added against {source} source lines (over {TEST_TO_SOURCE}x). Drop tests that restate the code, or fold them into a table"
        ),
    }]
}
