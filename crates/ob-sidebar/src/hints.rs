//! The task-line hints of a card: the icebox suggestion and a review environment's held findings (`idleDaysFor` of
//! `src/icebox-suggest.ts`, `parseHeld` of `src/review-held.ts` and `reviewLine` of `src/sidebar.ts`).

use serde_json::Value;

/// Milliseconds in a day.
const DAY_MS: f64 = 86_400_000.0;

/// What the icebox suggestion reads of a workspace.
#[derive(Debug, Clone, PartialEq)]
pub struct IdleFacts {
    /// The configured threshold in days; none turns the suggestion off.
    pub idle_days: Option<f64>,
    /// Every claimed branch has an open draft PR.
    pub draft_only: Option<bool>,
    /// Last commit, last PR update and last agent record (ms); the latest known one is the last activity.
    pub activity_ms: Vec<Option<f64>>,
    pub now: f64,
}

/// Whole days since the last known activity when `facts` call for a suggestion.
#[must_use]
pub fn idle_days_for(facts: &IdleFacts) -> Option<f64> {
    let latest = facts
        .activity_ms
        .iter()
        .flatten()
        .copied()
        .reduce(f64::max)?;
    let threshold = facts.idle_days?;

    if facts.draft_only != Some(true) {
        return None;
    }

    let days = ((facts.now - latest) / DAY_MS).floor();

    (days >= threshold).then_some(days)
}

/// The sidebar hint for a workspace whose `facts` are read: `draft PRs idle 3d · icebox?`.
#[must_use]
pub fn icebox_hint(facts: &IdleFacts) -> Option<String> {
    idle_days_for(facts).map(|days| format!("draft PRs idle {days}d · icebox?"))
}

/// How many findings a held review has and how many will be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldCounts {
    pub kept: usize,
    pub total: usize,
}

/// The findings of a held review's file, or none when it is not a held review.
#[must_use]
pub fn parse_held(raw: &str) -> Option<HeldCounts> {
    let json: Value = serde_json::from_str(raw).ok()?;
    let map = json.as_object()?;
    let findings = map.get("findings")?.as_array()?;

    let named = map
        .get("slug")
        .and_then(Value::as_str)
        .is_some_and(|slug| !slug.is_empty());
    let numbered = map
        .get("pr")
        .and_then(Value::as_f64)
        .is_some_and(|pr| pr != 0.0);

    if !(named && numbered) {
        return None;
    }

    let known: Vec<&Value> = findings
        .iter()
        .filter(|finding| {
            finding
                .get("severity")
                .and_then(Value::as_str)
                .is_some_and(|severity| ["change-requested", "nit", "future"].contains(&severity))
        })
        .collect();

    Some(HeldCounts {
        kept: known
            .iter()
            .filter(|finding| finding.get("keep") == Some(&Value::Bool(true)))
            .count(),
        total: known.len(),
    })
}

/// A review environment's record: the PR it reviews and where its preparation stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRecord {
    pub slug: String,
    pub pr: u64,
    pub status: String,
}

/// The card line of a review environment: its status and, once prepared, how many findings are held and will be sent.
#[must_use]
pub fn review_line(review: &ReviewRecord, held: Option<HeldCounts>) -> String {
    let base = format!("review {}#{}", review.slug, review.pr);

    match review.status.as_str() {
        "preparing" | "queued" => format!("{base} · preparing"),
        "approved" | "posted" => format!("{base} · {}", review.status),
        _ => held.map_or_else(
            || format!("{base} · ready"),
            |counts| format!("{base} · {}/{} held", counts.kept, counts.total),
        ),
    }
}
