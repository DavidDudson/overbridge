//! The agent's cleanup mark and local review, read against the worktrees (`markLive`, `markText` and `readHeadSha` of
//! `src/cleanup-mark.ts`, the review part of `parseLocalFacts` in `src/progress-facts.ts`).

use std::collections::BTreeMap;

use serde_json::Value;

/// What the liveness check needs of one repo's worktree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkRepo {
    /// HEAD's commit id; none reads as moved.
    pub sha: Option<String>,
    /// A PR is recorded or found for the repo's claim.
    pub pr: bool,
}

/// Whether a mark's `heads` still describe the workspace: every repo it names is still at that commit and has no PR.
#[must_use]
pub fn mark_live<Hasher: std::hash::BuildHasher>(
    heads: &BTreeMap<String, String>,
    repos: &std::collections::HashMap<String, MarkRepo, Hasher>,
) -> bool {
    !heads.is_empty()
        && heads.iter().all(|(repo, sha)| {
            repos
                .get(repo)
                .is_some_and(|found| found.sha.as_deref() == Some(sha.as_str()) && !found.pr)
        })
}

/// One line for status and the report: the reason, then the follow-up items.
#[must_use]
pub fn mark_text(reason: &str, items: &[String]) -> String {
    if items.is_empty() {
        reason.to_owned()
    } else {
        format!("{reason} (filed {})", items.join(", "))
    }
}

/// Whether `text` is a full commit id: 40 to 64 lowercase hex digits.
fn is_sha(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Where a worktree's HEAD points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadTarget {
    /// A detached HEAD holds the commit id.
    Sha(String),
    /// An attached one names a ref.
    Ref(String),
}

/// What the text of a HEAD file points at, or none when it is neither.
#[must_use]
pub fn head_target(head: &str) -> Option<HeadTarget> {
    let text = head.trim();

    if is_sha(text) {
        return Some(HeadTarget::Sha(text.to_owned()));
    }

    text.strip_prefix("ref: ")
        .filter(|name| !name.is_empty())
        .map(|name| HeadTarget::Ref(name.to_owned()))
}

/// The commit a ref names, from its loose file when there is one, else from `packed-refs`.
#[must_use]
pub fn ref_sha(name: &str, loose: Option<&str>, packed: Option<&str>) -> Option<String> {
    if let Some(text) = loose {
        let sha = text.trim();

        return is_sha(sha).then(|| sha.to_owned());
    }

    let suffix = format!(" {name}");
    let line = packed?
        .split('\n')
        .find(|candidate| candidate.ends_with(&suffix))?;
    let sha = line.split(' ').next()?;

    is_sha(sha).then(|| sha.to_owned())
}

/// What a local review found: when, how many findings and how many were fixed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalReview {
    pub at: f64,
    pub findings: f64,
    pub fixed: Option<f64>,
}

/// The review of a progress facts file's contents.
#[must_use]
pub fn parse_local_review(raw: &Value) -> Option<LocalReview> {
    let review = raw.as_object()?.get("review")?.as_object()?;

    Some(LocalReview {
        at: review.get("at")?.as_f64()?,
        findings: review.get("findings")?.as_f64()?,
        fixed: review.get("fixed").and_then(Value::as_f64),
    })
}
