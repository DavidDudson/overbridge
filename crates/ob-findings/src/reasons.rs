//! The reasons a finding may be not actioned, with the text `findings taxonomy` prints.

/// In taxonomy order.
pub(crate) const REASON_IDS: [&str; 18] = [
    "incorrect-claim",
    "misread-context",
    "spec-conflict",
    "repo-convention",
    "already-handled",
    "out-of-scope",
    "stale-knowledge",
    "tooling-false-positive",
    "outdated",
    "nitpick-style",
    "subjective-preference",
    "low-value",
    "duplicate",
    "deferred-followup",
    "needs-human",
    "left-unfixed",
    "user-dropped",
    "ignored",
];

/// `(id, counts as noise, meaning)`.
const MEANINGS: [(&str, bool, &str); 18] = [
    (
        "incorrect-claim",
        true,
        "the reviewer is factually wrong about what the code, language or library does",
    ),
    (
        "misread-context",
        true,
        "right in isolation, but it missed the surrounding code, a type, an invariant or a caller",
    ),
    (
        "spec-conflict",
        true,
        "contradicts the acceptance criteria, the issue or a decision the user made",
    ),
    (
        "repo-convention",
        true,
        "contradicts a documented convention of this repo (CLAUDE.md, lint config, an ADR)",
    ),
    (
        "already-handled",
        true,
        "handled elsewhere: an upstream guard, another layer, a test that exists",
    ),
    (
        "out-of-scope",
        true,
        "pre-existing or untouched code, or another item's work. Not this change's to fix",
    ),
    (
        "stale-knowledge",
        true,
        "the reviewer used outdated knowledge of a library, language or API version",
    ),
    (
        "tooling-false-positive",
        true,
        "a linter or scanner the reviewer relayed is wrong about this code",
    ),
    (
        "outdated",
        true,
        "the code changed after the comment, so it no longer applies",
    ),
    (
        "nitpick-style",
        true,
        "style, naming or formatting with no effect on behaviour",
    ),
    (
        "subjective-preference",
        true,
        "a valid alternative, not a better one",
    ),
    (
        "low-value",
        true,
        "true but not worth the change: speculative, unreachable, micro-optimisation",
    ),
    (
        "duplicate",
        true,
        "the same issue as another finding (name it with duplicate-of)",
    ),
    (
        "deferred-followup",
        false,
        "right, but postponed on purpose with a tracked follow-up. Name the item in the note",
    ),
    (
        "needs-human",
        false,
        "a judgement call left to the user. Counted as left, not fixed",
    ),
    (
        "left-unfixed",
        false,
        "not fixed by the apply step, no reason given yet. A more specific reason replaces it",
    ),
    (
        "user-dropped",
        true,
        "the user dropped it from a held review",
    ),
    (
        "ignored",
        true,
        "last resort, when none of the above fits. The note must say why",
    ),
];

pub(crate) fn find(id: &str) -> Option<&'static str> {
    REASON_IDS.iter().copied().find(|reason| *reason == id)
}

/// An unlisted reason counts as noise.
pub(crate) fn is_noise(id: &str) -> bool {
    MEANINGS
        .iter()
        .find(|(name, _, _)| *name == id)
        .is_none_or(|(_, noise, _)| *noise)
}

/// No final newline.
pub(crate) fn taxonomy() -> String {
    let mut lines = vec![
        "Actioned: fix as-suggested or different (fix).".to_owned(),
        "Not actioned needs one reason and a one-line note. Pick the most specific. ignored is the last resort.".to_owned(),
        String::new(),
    ];

    lines.extend(MEANINGS.iter().map(|(id, noise, meaning)| {
        let kind = if *noise { "noise    " } else { "not noise" };

        format!("{id:<22} {kind}  {meaning}")
    }));
    lines.join("\n")
}
