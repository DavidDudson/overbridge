use std::collections::BTreeMap;

use jiff::Timestamp;
use ob_gui_api::{Header, HeaderLayer, HeaderPr, HeaderRepo, PrState, Token};
use ob_proto::gui::{Inbox, TopFlagged, TopMenu, TopMenuPr, TopWatch};
use pretty_assertions::assert_eq;
use serde_json::json;

use super::{Body, Handled, Message, NOTHING, Panel, panel, watch_line};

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
            ("Unread", unread.map(|id| (id.to_owned(), true)).to_vec()),
            ("Delivered", vec![("earlier".to_owned(), false)]),
        ]
    );
}

#[test]
fn a_row_leads_to_its_turn_only_once_it_is_handled() {
    let mut claimed = event("info", "claimed", 1, true);
    claimed["turnAt"] = json!(7);
    let read = inbox(
        &json!([
            event("info", "new", 1, false),
            claimed,
            event("info", "old", 1, true)
        ]),
        2,
    );

    let Body::Listed(runs) = panel(Some(&read), &BTreeMap::new(), now()).body else {
        panic!("no rows");
    };
    let got: Vec<_> = runs
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .map(|row| (row.id, row.turn))
        .collect();

    assert_eq!(
        got,
        [
            ("new".to_owned(), Handled::NotYet),
            ("claimed".to_owned(), Handled::In(7)),
            ("old".to_owned(), Handled::Unrecorded),
        ]
    );
}

#[test]
fn read_messages_are_told_apart_by_acknowledgement() {
    let mut acked = event("message", "acked", 1, true);
    acked["ackedAtMs"] = json!(300_000);
    let mut replaced = event("ci-failure", "replaced", 1, true);
    replaced["superseded"] = json!(true);
    let read = inbox(
        &json!([
            acked,
            replaced,
            event("message", "new", 1, false),
            event("message", "seen", 1, true)
        ]),
        2,
    );

    assert_eq!(
        runs(panel(Some(&read), &BTreeMap::new(), now())),
        [
            ("Unread", vec![("new".to_owned(), true)]),
            ("Delivered", vec![("seen".to_owned(), false)]),
            ("Acknowledged", vec![("acked".to_owned(), false)]),
            ("Superseded", vec![("replaced".to_owned(), false)]),
        ]
    );
    let Body::Listed(runs) = panel(Some(&read), &BTreeMap::new(), now()).body else {
        panic!("no rows");
    };
    let said = &runs[2].1[0].detail;
    assert_eq!(said.last().map(String::as_str), Some("Acknowledged 5m ago"));
}

#[test]
fn a_row_the_user_toggled_stays_as_chosen() {
    let read = inbox(
        &json!([
            event("info", "new", 1, false),
            event("info", "old", 1, true)
        ]),
        1,
    );
    let chosen = BTreeMap::from([("new".to_owned(), false), ("old".to_owned(), true)]);

    assert_eq!(
        runs(panel(Some(&read), &chosen, now())),
        [
            ("Unread", vec![("new".to_owned(), false)]),
            ("Delivered", vec![("old".to_owned(), true)]),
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

const URL: &str = "https://github.com/acme/app/pull/12";

fn headed(state: PrState, layer: Option<HeaderLayer>) -> Header {
    Header {
        repos: vec![HeaderRepo {
            repo: "app".to_owned(),
            prs: vec![HeaderPr {
                number: 12,
                url: URL.to_owned(),
                state,
                layer,
                ..HeaderPr::default()
            }],
        }],
        ..Header::default()
    }
}

fn menu(watch: Option<TopWatch>) -> TopMenu {
    TopMenu {
        ws: "w1".to_owned(),
        dir: "/w1".to_owned(),
        editor: None,
        projects: Vec::new(),
        kept: None,
        buttons: Vec::new(),
        keys: Vec::new(),
        prs: vec![TopMenuPr {
            url: URL.to_owned(),
            reference: "acme/app#12".to_owned(),
            head: None,
            watch,
            flagged: None,
            entries: Vec::new(),
        }],
    }
}

#[test]
fn a_flagged_pull_request_says_what_the_nudges_stopped_over() {
    let header = headed(PrState::Pending, None);
    let mut read = menu(Some(TopWatch::Stuck));
    read.prs[0].flagged = Some(TopFlagged {
        nudges: 3,
        about: "auth-tests".to_owned(),
    });

    let line = watch_line(Some(&header), Some(&Ok(read)));

    assert_eq!(
        (line.words.as_str(), line.ink, line.acts),
        (
            "Stopped after 3 nudges about auth-tests",
            Token::StatusFailed,
            true
        )
    );
}

#[test]
fn only_a_given_up_message_offers_another_try_and_says_why_it_was_sent() {
    let mut stuck = event("check-result", "stuck", 500, false);
    stuck["stuck"] = json!(true);
    let mut nudge = event("info", "nudge", 400, false);
    nudge["why"] = json!("It was at rest");
    let read = inbox(&json!([stuck, nudge]), 0);

    let Body::Listed(runs) = panel(Some(&read), &BTreeMap::new(), now()).body else {
        panic!("rows");
    };
    let got: Vec<_> = runs[0]
        .1
        .iter()
        .map(|row| {
            let why = row.detail.iter().any(|line| line == "It was at rest");

            (row.id.as_str(), row.again, row.line_ink, why)
        })
        .collect();

    assert_eq!(
        got,
        [
            ("stuck", true, Token::StatusFailed, false),
            ("nudge", false, Token::InkMuted, true),
        ]
    );
}

#[test]
fn the_watch_line_states_the_mark_and_takes_the_menus_entry() {
    let cases = [
        (TopWatch::Watching, "Watching #12", Token::InkMuted),
        (TopWatch::Stuck, "Watching #12", Token::InkMuted),
        (
            TopWatch::Paused,
            "Watching #12 is paused.",
            Token::StatusAttention,
        ),
        (
            TopWatch::Off,
            "Not watching #12. It won't hear about CI, conflicts or reviews.",
            Token::InkMuted,
        ),
        (
            TopWatch::Pending,
            "Not watching #12 yet. The watch takes it once the workspace finishes.",
            Token::InkMuted,
        ),
    ];
    for (watch, words, ink) in cases {
        let line = watch_line(
            Some(&headed(PrState::Pending, None)),
            Some(&Ok(menu(Some(watch)))),
        );

        assert_eq!(
            (line.words.as_str(), line.ink, line.acts),
            (words, ink, true)
        );
    }
}

#[test]
fn without_an_open_pr_the_watch_line_offers_nothing() {
    let cases = [
        (
            Header::default(),
            "Watching starts once it has a pull request.",
        ),
        (
            headed(PrState::Merged, None),
            "Merged, so it is no longer watched.",
        ),
        (
            headed(PrState::Closed, None),
            "Closed, so it is not watched.",
        ),
    ];
    for (header, words) in cases {
        let line = watch_line(Some(&header), Some(&Ok(menu(Some(TopWatch::Watching)))));

        assert_eq!((line.words.as_str(), line.acts), (words, false));
    }
}

#[test]
fn the_watch_line_names_the_layer_of_a_stack() {
    let layer = HeaderLayer { number: 2, of: 3 };
    let header = headed(PrState::Pending, Some(layer));
    let line = watch_line(Some(&header), Some(&Ok(menu(Some(TopWatch::Watching)))));

    assert_eq!(line.words, "Watching #12 (layer 2 of 3)");
}
