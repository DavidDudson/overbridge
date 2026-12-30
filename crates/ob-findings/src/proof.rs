//! What triggers a finding, and the mark for a bug that does not say.

use serde_json::Value;

use crate::fields::{Object, text};
use crate::js;

pub(crate) const MAX_UNITS: usize = 2000;

const UNPROVEN: &str = "Unproven: no trigger steps";

const BUG_CATEGORIES: [&str; 8] = [
    "bug",
    "correctness",
    "potential issue",
    "failure-paths",
    "database",
    "production-protector",
    "security",
    "github-actions",
];

fn bug_category(category: &str) -> bool {
    BUG_CATEGORIES
        .iter()
        .any(|bug| category.eq_ignore_ascii_case(bug))
}

/// The stored form of a given proof; `None` when it says nothing.
pub(crate) fn stored(given: &str) -> Option<String> {
    let kept = js::trim(js::utf16_prefix(js::trim(given), MAX_UNITS));

    (!kept.is_empty()).then(|| kept.to_owned())
}

/// The `Proof:` paragraph of a review comment, bold or not.
pub(crate) fn in_body(body: &str) -> Option<String> {
    let mut rows = body.lines().map(str::trim);
    let first = rows.find_map(|row| {
        let bare = row.trim_start_matches('*');
        let (label, rest) = bare.split_once(':')?;

        label
            .trim_end_matches('*')
            .eq_ignore_ascii_case("proof")
            .then(|| rest.trim_start_matches('*').trim())
    })?;
    let said = std::iter::once(first)
        .chain(rows.take_while(|row| !row.is_empty()))
        .collect::<Vec<_>>()
        .join("\n");

    stored(&said)
}

/// The line a listing shows: the proof, or the unproven mark on a bug without one.
///
/// `bug` is what the reviewer said; with nothing said, the category decides.
#[must_use]
pub fn line(bug: Option<bool>, category: &str, proof: &str) -> Option<String> {
    let proof = js::trim(proof);

    if !proof.is_empty() {
        return Some(format!("Proof: {proof}"));
    }

    bug.unwrap_or_else(|| bug_category(category))
        .then(|| UNPROVEN.to_owned())
}

/// Triage's category, when it has one, overrides what the reviewer said.
fn bug_of(record: &Object) -> Option<bool> {
    text(record, "triageCategory")
        .filter(|category| !category.is_empty())
        .map(bug_category)
        .or_else(|| record.get("bug").and_then(Value::as_bool))
}

pub(crate) fn of(record: &Object) -> Option<String> {
    line(
        bug_of(record),
        text(record, "category").unwrap_or_default(),
        text(record, "proof").unwrap_or_default(),
    )
}

pub(crate) fn unproven(record: &Object) -> bool {
    of(record).is_some_and(|shown| shown == UNPROVEN)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{in_body, line};

    #[test]
    fn a_listing_shows_the_proof_or_marks_a_bug() {
        let unproven = Some("Unproven: no trigger steps");
        let table = [
            (None, "failure-paths", "", unproven),
            (None, "Security", "  ", unproven),
            (Some(true), "readability", "", unproven),
            (Some(false), "failure-paths", "", None),
            (None, "readability", "", None),
            (None, "readability", "Save it", Some("Proof: Save it")),
        ];

        for (bug, category, proof, want) in table {
            assert_eq!(
                line(bug, category, proof).as_deref(),
                want,
                "{category}/{proof}"
            );
        }
    }

    #[test]
    fn a_comment_gives_its_proof_paragraph() {
        let table = [
            (
                "Broken.\n\nProof: click Save\nnothing happens\n\nFix it.",
                Some("click Save\nnothing happens"),
            ),
            ("**Proof:** click Save", Some("click Save")),
            ("**Proof**: click Save", Some("click Save")),
            ("No proof here: none", None),
            ("Proof:", None),
        ];

        for (body, want) in table {
            assert_eq!(in_body(body).as_deref(), want, "{body}");
        }
    }
}
