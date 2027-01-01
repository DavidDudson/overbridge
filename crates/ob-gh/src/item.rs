//! One issue or PR as the bulk read reports it, and the one-line renderings of it.

use ob_forge::{ForgeItem, ItemKind};
use serde_json::{Map, Value};

/// Newest comments an issue or PR read keeps; the cache holds them, so a hit must stay cheap.
pub(crate) const COMMENTS_KEPT: usize = 30;

/// Fields a caller may pick with `--fields`; every item has the first group, PRs the second.
pub(crate) const ITEM_FIELDS: [&str; 19] = [
    "number",
    "kind",
    "repo",
    "title",
    "state",
    "url",
    "labels",
    "author",
    "updatedAt",
    "closedAt",
    "mergedAt",
    "body",
    "comments",
    "commentCount",
    "assignees",
    "milestone",
    "parent",
    "subIssues",
    "blockedBy",
];
/// PR-only fields.
pub(crate) const PR_ONLY_FIELDS: [&str; 10] = [
    "isDraft",
    "head",
    "base",
    "headSha",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
    "checks",
    "unresolved",
    "closes",
];
/// Fields `pr-state` shows by default.
pub(crate) const STATE_FIELDS: [&str; 13] = [
    "number",
    "kind",
    "title",
    "state",
    "url",
    "isDraft",
    "head",
    "headSha",
    "mergeable",
    "mergeStateStatus",
    "reviewDecision",
    "checks",
    "unresolved",
];
/// Fields shown by default.
pub(crate) const DEFAULT_FIELDS: [&str; 7] = [
    "number", "kind", "title", "state", "url", "labels", "closedAt",
];

/// The named fields of `item`, skipping those it lacks, in the order asked.
#[must_use]
pub(crate) fn pick(item: &ForgeItem, fields: &[String]) -> Map<String, Value> {
    let all = item.to_object();
    let mut out = Map::new();
    for field in fields {
        if let Some(value) = all.get(field) {
            out.insert(field.clone(), value.clone());
        }
    }
    out
}

/// `2m`, `3h`, `4d`: an age for a line.
#[must_use]
pub fn age_text(ms: u64) -> String {
    ob_time::age::SHORT_DAYS.unsigned_ms(ms)
}

/// One line per item: `#12 issue CLOSED 2026-01-02 "title" [a,b] url`, a PR with its live state.
#[must_use]
pub(crate) fn item_line(item: &ForgeItem, live_state: bool) -> String {
    use std::fmt::Write as _;
    let mut line = format!("#{} {} {}", item.number, item.kind.word(), item.state);
    if item.is_draft == Some(true) {
        line.push_str(" draft");
    }
    if let Some(closed) = item.closed_at.as_deref().filter(|day| !day.is_empty()) {
        line.push(' ');
        line.extend(closed.chars().take(10));
    }
    write!(line, " \"{}\"", item.title).unwrap_or_default();
    if !item.labels.is_empty() {
        write!(line, " [{}]", item.labels.join(",")).unwrap_or_default();
    }
    if item.kind == ItemKind::Pr && (live_state || item.state == "OPEN") {
        let or_unknown = |value: &Option<String>| value.clone().unwrap_or_else(|| "?".into());
        write!(
            line,
            " checks:{} merge:{}/{} review:{} threads:{}",
            or_unknown(&item.checks),
            or_unknown(&item.mergeable),
            or_unknown(&item.merge_state_status),
            item.review_decision.as_deref().unwrap_or("NONE"),
            item.unresolved
                .map_or_else(|| "?".into(), |count| count.to_string()),
        )
        .unwrap_or_default();
    }
    write!(line, " {}", item.url).unwrap_or_default();
    line
}

/// `linked` lines: what closes what.
#[must_use]
pub(crate) fn linked_lines(items: &[Option<&ForgeItem>], asked: &[u64]) -> Vec<String> {
    items
        .iter()
        .zip(asked)
        .map(|(item, asked_number)| {
            let Some(item) = item else {
                return format!("#{asked_number} not found");
            };
            if item.kind == ItemKind::Pr {
                let closes = match item.closes.as_deref() {
                    Some(list) if !list.is_empty() => list
                        .iter()
                        .map(|number| format!("#{number}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                    _ => "nothing".into(),
                };
                return format!("#{} pr closes {closes}", item.number);
            }
            let by = match item.closed_by.as_deref() {
                Some(list) if !list.is_empty() => list
                    .iter()
                    .map(|pull| format!("#{} {}", pull.number, pull.state))
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => "no PR".into(),
            };
            format!("#{} issue closed by {by}", item.number)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0, "0s")]
    #[case(89_000, "89s")]
    #[case(89_600, "2m")]
    #[case(90_000, "2m")]
    #[case(5_399_000, "90m")]
    #[case(5_400_000, "2h")]
    #[case(172_799_000, "48h")]
    #[case(172_800_000, "2d")]
    fn ages(#[case] ms: u64, #[case] text: &str) {
        assert_eq!(age_text(ms), text);
    }
}
