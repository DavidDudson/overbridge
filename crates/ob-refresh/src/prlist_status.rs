//! What the checks say about a PR, and why a PR list could not be read.
//!
//! Strings compare by UTF-16 unit and fold case by ASCII alone for these patterns, as JavaScript does, rather than by byte order and Unicode folding.

use std::cmp::Ordering;

use ob_prlist::{Bots, Check, CheckFact, CheckOutcome};

/// Why a PR list could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bad {
    /// The refresh keeps its rows and records this message.
    Error(String),
    /// A reply or file this cannot judge.
    Unsupported,
}

/// `a < b` by UTF-16 unit.
#[must_use]
pub fn cmp16(arg: &str, byte: &str) -> Ordering {
    arg.encode_utf16().cmp(byte.encode_utf16())
}

/// Sorted strings, without duplicates when `unique`.
#[must_use]
pub fn sorted16(mut names: Vec<String>, unique: bool) -> Vec<String> {
    names.sort_by(|arg, byte| cmp16(arg, byte));

    if unique {
        names.dedup();
    }

    names
}

fn is_advisory(bots: Bots, ch: &Check) -> bool {
    bots.is_advisory(ch.name.as_deref().or(ch.context.as_deref()).unwrap_or(""))
}

/// The row's `ci` for GitHub's rollup `state`, with `CodeRabbit`'s checks left out.
#[must_use]
pub fn ci_of_checks(bots: Bots, state: Option<&str>, checks: &[Check]) -> &'static str {
    let facts: Vec<CheckFact<'_>> = checks
        .iter()
        .map(|ch| CheckFact {
            name: ch.name.as_deref().or(ch.context.as_deref()).unwrap_or(""),
            outcome: if !failing_checks(bots, std::slice::from_ref(ch)).is_empty() {
                CheckOutcome::Failed
            } else if running(ch) {
                CheckOutcome::Running
            } else {
                CheckOutcome::Passed
            },
        })
        .collect();

    bots.ci_rollup(state, &facts)
}

fn running(ch: &Check) -> bool {
    ch.status.as_deref().map_or_else(
        || matches!(ch.state.as_deref(), Some("PENDING" | "EXPECTED")),
        |string| string != "COMPLETED",
    )
}

/// The sorted, distinct names of the checks still running.
#[must_use]
pub fn pending_checks(bots: Bots, checks: &[Check]) -> Vec<String> {
    let names = checks
        .iter()
        .filter(|ch| running(ch) && !is_advisory(bots, ch))
        .map(|ch| {
            ch.name
                .as_deref()
                .or(ch.context.as_deref())
                .unwrap_or("")
                .to_owned()
        })
        .collect();

    sorted16(names, true)
}

/// The sorted, distinct names of the failed checks, at most `MAX_FAILING`.
#[must_use]
pub fn failing_checks(bots: Bots, checks: &[Check]) -> Vec<String> {
    let names = checks
        .iter()
        .filter_map(|ch| {
            let failed = ch.status.as_deref().map_or_else(
                || matches!(ch.state.as_deref(), Some("FAILURE" | "ERROR")),
                |string| {
                    string == "COMPLETED"
                        && matches!(
                            ch.conclusion.as_deref(),
                            Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED")
                        )
                },
            );
            let name = ch.name.as_deref().or(ch.context.as_deref())?;

            (failed && !name.is_empty() && !bots.is_advisory(name)).then(|| name.to_owned())
        })
        .collect();

    sorted16(names, true).into_iter().take(10).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit_bots::BOTS;
    use pretty_assertions::assert_eq;

    #[test]
    fn checks_are_named_once_in_utf16_order() {
        let run = |name: &str, status: &str, conclusion: &str| Check {
            name: Some(name.to_owned()),
            status: Some(status.to_owned()),
            conclusion: Some(conclusion.to_owned()),
            ..Check::default()
        };
        let checks = [
            run("b", "COMPLETED", "FAILURE"),
            run("b", "COMPLETED", "TIMED_OUT"),
            run("a", "COMPLETED", "ACTION_REQUIRED"),
            run("c", "COMPLETED", "SUCCESS"),
            run("d", "IN_PROGRESS", ""),
        ];

        assert_eq!(failing_checks(BOTS, &checks), vec!["a", "b"]);
        assert_eq!(pending_checks(BOTS, &checks), vec!["d"]);
        assert_eq!(cmp16("\u{ffff}", "\u{10000}"), Ordering::Greater);
    }
}
