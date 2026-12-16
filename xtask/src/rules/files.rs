//! `file-lines`: a file longer than the ceiling is doing too much. Files that are already longer have
//! their own ceiling in `[file-lines.allow]`, which can only go down.

use crate::Violation;
use crate::config::FileLines;

/// Rule id: a file is longer than its ceiling.
pub const LINES: &str = "file-lines";
/// Rule id: a file's own ceiling is higher than its length, or its file is gone.
pub const STALE: &str = "file-lines-stale";

/// Checks `(path, line count)` pairs against `limits`.
#[must_use]
pub fn check(files: &[(String, usize)], limits: &FileLines) -> Vec<Violation> {
    let mut out = Vec::new();
    for (path, lines) in files {
        let own = limits.allow.get(path).copied();
        let ceiling = own.unwrap_or(limits.max);
        if *lines > ceiling {
            out.push(Violation::new(
                path,
                1,
                LINES,
                format!(
                    "{lines} lines, at most {ceiling}; split the file, or raise [file-lines.allow] in arch/arch.toml in this diff"
                ),
            ));
        } else if own.is_some() && *lines < ceiling {
            let advice = if *lines <= limits.max {
                format!(
                    "remove its [file-lines.allow] entry, the default {} fits",
                    limits.max
                )
            } else {
                format!("lower its [file-lines.allow] entry to {lines}")
            };
            out.push(Violation::new(
                path,
                1,
                STALE,
                format!("{lines} lines but its ceiling is {ceiling}; {advice}"),
            ));
        }
    }
    for path in limits.allow.keys() {
        if !files.iter().any(|(name, _)| name == path) {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                STALE,
                format!("[file-lines.allow] names {path}, which does not exist"),
            ));
        }
    }
    out
}

/// The files longer than `over` lines, longest first: what `--report` prints.
#[must_use]
pub fn longest(files: &[(String, usize)], over: usize) -> Vec<(String, usize)> {
    let mut long: Vec<(String, usize)> = files
        .iter()
        .filter(|(_, lines)| *lines > over)
        .cloned()
        .collect();
    long.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    long
}
