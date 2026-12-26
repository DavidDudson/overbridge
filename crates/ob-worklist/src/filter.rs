use ob_termtext::strip_control;

use ob_proto::gui::WorkRow;

use crate::rank::{Ranked, key_of};

/// Every term must match, ignoring case: `label:x`, `stream:3` or `s3`, `status:blocked`, else text in key or title.
#[must_use]
pub fn matches_filter(item: &Ranked, query: &str) -> bool {
    matches_terms(&item.row, &item.key, Some(item.stream), query)
}

#[must_use]
pub fn matches_row(row: &WorkRow, stream: Option<usize>, query: &str) -> bool {
    matches_terms(row, &key_of(row), stream, query)
}

fn matches_terms(row: &WorkRow, key: &str, stream: Option<usize>, query: &str) -> bool {
    query
        .to_lowercase()
        .split_whitespace()
        .all(|term| matches_term(row, key, stream, term))
}

fn is_stream_term(term: &str) -> bool {
    term.strip_prefix('s').is_some_and(|digits| {
        !digits.is_empty() && digits.chars().all(|digit| digit.is_ascii_digit())
    })
}

fn is_stream(stream: Option<usize>, digits: &str) -> bool {
    stream.is_some_and(|stream| stream.to_string() == digits)
}

fn matches_field(row: &WorkRow, stream: Option<usize>, field: &str, value: &str) -> Option<bool> {
    match field {
        "label" => Some(
            row.labels
                .iter()
                .any(|label| label.to_lowercase().contains(value)),
        ),
        "stream" => Some(is_stream(stream, value.strip_prefix('s').unwrap_or(value))),
        "status" => Some(row.status.as_str() == value),
        _ => None,
    }
}

fn matches_term(row: &WorkRow, key: &str, stream: Option<usize>, term: &str) -> bool {
    let by_field = term
        .split_once(':')
        .filter(|(_, value)| !value.is_empty())
        .and_then(|(field, value)| matches_field(row, stream, field, value));

    if let Some(found) = by_field {
        return found;
    }

    if is_stream_term(term) {
        return term
            .strip_prefix('s')
            .is_some_and(|digits| is_stream(stream, digits));
    }

    key.to_lowercase().contains(term) || row.title.to_lowercase().contains(term)
}

/// Keeps rank order.
#[must_use]
pub fn filter_ranked(list: &[Ranked], query: &str) -> Vec<Ranked> {
    if query.trim().is_empty() {
        return list.to_vec();
    }

    list.iter()
        .filter(|item| matches_filter(item, query))
        .cloned()
        .collect()
}

fn blocker_line(all: &[Ranked], key: &str) -> String {
    all.iter().find(|other| other.key == key).map_or_else(
        || format!("{key} (not on the list, assumed open)"),
        |other| format!("{key} {} ({})", other.row.title, other.row.status.as_str()),
    )
}

#[must_use]
pub fn detail_lines(item: &Ranked, all: &[Ranked]) -> Vec<String> {
    let row = &item.row;
    let labels = if row.labels.is_empty() {
        "none".to_owned()
    } else {
        row.labels.join(", ")
    };
    let mut lines = vec![
        format!("{}  {}", item.key, row.title),
        format!(
            "status: {}   rank: {}   stream: s{}{}",
            row.status.as_str(),
            item.rank,
            item.stream,
            if item.ready { "   ready" } else { "" }
        ),
        format!("rank reasons: {}", item.reasons.join(", ")),
        format!("labels: {labels}"),
    ];

    if let Some(epic) = row.epic.as_ref().filter(|epic| !epic.is_empty()) {
        let title = row.epic_title.as_ref().filter(|title| !title.is_empty());
        lines.push(format!(
            "epic: {epic}{}",
            title.map_or_else(String::new, |title| format!(" {}", strip_control(title)))
        ));
    }

    if let Some(above) = row
        .parent
        .as_ref()
        .filter(|above| row.epic.as_ref() != Some(above))
    {
        lines.push(format!("parent: {above}"));
    }

    lines.push(if row.blocked_by.is_empty() {
        "blocked by: nothing".to_owned()
    } else {
        "blocked by:".to_owned()
    });
    lines.extend(
        row.blocked_by
            .iter()
            .map(|key| format!("  {}", blocker_line(all, key))),
    );
    lines.push(format!("link: {}", row.url));

    lines
}
