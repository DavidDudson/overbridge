use std::collections::BTreeMap;

use jiff::Timestamp;
use ob_proto::gui::Inbox;
use pretty_assertions::assert_eq;
use serde_json::json;

use super::{Body, Message, NOTHING, Panel, panel};

fn inbox(events: &serde_json::Value, handled: u64) -> Inbox {
    serde_json::from_value(json!({"ws": "w", "events": events, "handled": handled}))
        .expect("an inbox")
}

fn now() -> Timestamp {
    Timestamp::from_millisecond(600_000).expect("a time")
}

fn event(category: &str, id: &str, at_ms: u64, read: bool) -> serde_json::Value {
    json!({"category": category, "summary": id, "ageSecs": 0, "read": read, "stuck": false,
        "id": id, "atMs": at_ms})
}

fn runs(panel: Panel) -> Vec<(&'static str, Vec<(String, bool)>)> {
    let Body::Listed(runs) = panel.body else {
        return Vec::new();
    };

    runs.into_iter()
        .map(|(head, rows)| {
            let rows = rows.into_iter().map(|row| (row.id, row.open)).collect();

            (head, rows)
        })
        .collect()
}

#[test]
fn unread_are_open_and_ordered_by_kind_then_time() {
    let read = inbox(
        &json!([
            event("info", "info", 500, false),
            event("next-stack", "next", 500, false),
            event("check-result", "check", 500, false),
            event("review-feedback", "review", 500, false),
            event("ci-failure", "ci-old", 100, false),
            event("ci-failure", "ci-new", 200, false),
            event("conflict", "conflict", 50, false),
            event("conflict", "earlier", 900, true),
        ]),
        1,
    );
    let got = panel(Some(&read), &BTreeMap::new(), now());

    assert_eq!(got.head, "7 unread · 1 handled");
    let unread = [
        "conflict", "ci-new", "ci-old", "review", "check", "next", "info",
    ];
    assert_eq!(
        runs(got),
        [
            (
                "Unread",
                unread.map(|id| (id.to_owned(), true)).to_vec()
            ),
            ("Earlier", vec![("earlier".to_owned(), false)]),
        ]
    );
}

#[test]
fn a_row_the_user_toggled_stays_as_chosen() {
    let read = inbox(
        &json!([event("info", "new", 1, false), event("info", "old", 1, true)]),
        1,
    );
    let chosen = BTreeMap::from([("new".to_owned(), false), ("old".to_owned(), true)]);

    assert_eq!(
        runs(panel(Some(&read), &chosen, now())),
        [
            ("Unread", vec![("new".to_owned(), false)]),
            ("Earlier", vec![("old".to_owned(), true)]),
        ]
    );
}

#[test]
fn a_row_says_who_sent_it_when_and_how_it_arrived() {
    let read = inbox(
        &json!([{"category": "check-result", "summary": "31\u{1b}passed", "ageSecs": 0, "read": true,
            "stuck": false, "id": "c", "atMs": 0, "body": "one\n\ntwo\u{7}", "sender": "check-queue",
            "route": "tool-call", "readAtMs": 300_000, "reportPath": "/ws/tmp/test.log"}]),
        1,
    );
    let Body::Listed(mut listed) = panel(Some(&read), &BTreeMap::new(), now()).body else {
        panic!("rows");
    };
    let row: Message = listed.remove(0).1.remove(0);

    assert_eq!(
        (row.summary.as_str(), row.line.as_str(), row.detail),
        (
            "31 passed",
            "Check queue · 10m ago · delivered during a tool call",
            [
                "one",
                "two ",
                "How it arrived: delivered during a tool call, 5m ago",
                "Report: /ws/tmp/test.log",
            ]
            .map(str::to_owned)
            .to_vec()
        )
    );
}

#[test]
fn without_messages_the_panel_says_why() {
    let empty = inbox(&json!([]), 0);
    let said = [None, Some(&empty)].map(|read| {
        let got = panel(read, &BTreeMap::new(), now());

        (got.head, got.body)
    });

    assert_eq!(
        said,
        [
            (String::new(), Body::Said("Loading")),
            ("0 unread · 0 handled".to_owned(), Body::Said(NOTHING)),
        ]
    );
}
