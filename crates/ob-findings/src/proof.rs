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
        .chain(
            rows.skip_while(|row| first.is_empty() && row.is_empty())
                .take_while(|row| !row.is_empty()),
        )
        .collect::<Vec<_>>()
        .join("\n");

    stored(&said)
}

/// `of`, unless the text shown beside it already has the paragraph.
pub(crate) fn beside(record: &Object, said: &str) -> Option<String> {
    of(record).filter(|_| in_body(said).is_none())
}

/// A finding's detail without the unproven mark, which stays off GitHub.
#[must_use]
pub fn without_mark(detail: &str) -> &str {
    detail.strip_suffix(UNPROVEN).map_or(detail, str::trim_end)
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

    use serde_json::json;

    use super::{beside, in_body, line, without_mark};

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
    fn a_proof_already_shown_is_not_added_again() {
        let record = json!({"proof": "click Save"});
        let record = record.as_object().expect("object");

        assert_eq!(beside(record, "Broken.\n\nProof: click Save"), None);
        assert_eq!(
            beside(record, "Broken.").as_deref(),
            Some("Proof: click Save")
        );
    }

    #[test]
    fn a_posted_comment_drops_the_unproven_mark() {
        assert_eq!(
            without_mark("Broken.\n\nUnproven: no trigger steps"),
            "Broken."
        );
        assert_eq!(without_mark("Broken."), "Broken.");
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
            (
                "**Proof:**\n\n1. Save\n2. Lost\n\nFix.",
                Some("1. Save\n2. Lost"),
            ),
            ("No proof here: none", None),
            ("Proof:", None),
        ];

        for (body, want) in table {
            assert_eq!(in_body(body).as_deref(), want, "{body}");
        }
    }
}
