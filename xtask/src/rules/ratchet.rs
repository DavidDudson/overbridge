//! The ceiling rules share one shape: a count per crate against a number in `arch/arch.toml`. Over the
//! number is a finding; under it is a finding too, so a ceiling can only be lowered, never left loose.

use crate::Violation;
use crate::config::Ceilings;

/// One crate's measured count, and where a finding about it is reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted<'a> {
    /// Package name.
    pub krate: &'a str,
    /// Manifest path relative to the repo root.
    pub manifest: &'a str,
    /// The measured count.
    pub actual: usize,
    /// Extra text for an over-ceiling finding, such as the cycle groups.
    pub detail: String,
}

/// Compares every crate's count with its ceiling. `over` and `stale` are the two rule ids, `what` names
/// the thing counted and `table` the `arch.toml` table to edit.
#[must_use]
pub fn check(
    (over, stale): (&'static str, &'static str),
    what: &str,
    table: &str,
    counted: &[Counted<'_>],
    limits: &Ceilings,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for row in counted {
        let listed = limits.crates.get(row.krate).copied();
        let ceiling = listed.unwrap_or(limits.default);
        if row.actual > ceiling {
            out.push(Violation::new(
                row.manifest,
                1,
                over,
                format!(
                    "{} has {} {what}, ceiling {ceiling}; reduce it, or raise [{table}] in arch/arch.toml in this diff{}",
                    row.krate, row.actual, row.detail
                ),
            ));
        } else if listed.is_some() && row.actual < ceiling {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                stale,
                format!(
                    "[{table}] gives {} {ceiling} {what} but it has {}; lower the ceiling to {}",
                    row.krate, row.actual, row.actual
                ),
            ));
        }
    }
    for name in limits.crates.keys() {
        if !counted.iter().any(|row| row.krate == name) {
            out.push(Violation::new(
                "arch/arch.toml",
                1,
                stale,
                format!("[{table}] names {name}, which is not in the workspace"),
            ));
        }
    }
    out
}
