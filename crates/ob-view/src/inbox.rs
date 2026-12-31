//! The inbox as a view: unread first, newest first, read-only.

use ob_proto::gui::{Inbox, InboxRoute, InboxRow, InboxSender};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub ws: String,
    pub now_ms: u64,
    /// Read events no longer in `events`.
    #[serde(default)]
    pub trimmed: u64,
    #[serde(default)]
    pub events: Vec<EventIn>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventIn {
    #[serde(default)]
    pub id: String,
    pub category: String,
    pub summary: String,
    pub at_ms: u64,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub report_path: Option<String>,
    #[serde(default)]
    pub sender: Option<InboxSender>,
    #[serde(default)]
    pub route: Option<InboxRoute>,
    #[serde(default)]
    pub read_at_ms: Option<u64>,
    #[serde(default)]
    pub acked_at_ms: Option<u64>,
    #[serde(default)]
    pub superseded_at_ms: Option<u64>,
    #[serde(default)]
    pub turn_at: Option<u64>,
    #[serde(default)]
    pub gave_up_at_ms: Option<u64>,
    #[serde(default)]
    pub why: Option<String>,
}

#[must_use]
pub fn inbox(input: &Input) -> Inbox {
    let mut events: Vec<&EventIn> = input.events.iter().collect();

    events.sort_by_key(|event| (event.read_at_ms.is_some(), std::cmp::Reverse(event.at_ms)));

    let handled = events
        .iter()
        .filter(|event| event.read_at_ms.is_some())
        .count();

    Inbox {
        ws: input.ws.clone(),
        handled: u64::try_from(handled)
            .unwrap_or(u64::MAX)
            .saturating_add(input.trimmed),
        events: events
            .into_iter()
            .map(|event| {
                let read = event.read_at_ms.is_some();

                InboxRow {
                    category: event.category.clone(),
                    summary: event.summary.clone(),
                    age_secs: input.now_ms.saturating_sub(event.at_ms) / 1000,
                    read,
                    stuck: !read && event.gave_up_at_ms.is_some(),
                    id: event.id.clone(),
                    at_ms: event.at_ms,
                    body: event.body.clone(),
                    report_path: event.report_path.clone(),
                    sender: event.sender,
                    route: event.route,
                    read_at_ms: event.read_at_ms,
                    acked_at_ms: event.acked_at_ms,
                    superseded: event.superseded_at_ms.is_some(),
                    turn_at: event.turn_at,
                    why: event.why.clone(),
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn handled_counts_the_trimmed_events_too() {
        let input: Input = serde_json::from_value(serde_json::json!({
            "ws": "w1",
            "nowMs": 9,
            "trimmed": 7,
            "events": [
                {"category": "info", "summary": "read", "atMs": 1, "readAtMs": 2},
                {"category": "info", "summary": "unread", "atMs": 1},
            ],
        }))
        .unwrap();

        assert_eq!(inbox(&input).handled, 8);
    }
}
