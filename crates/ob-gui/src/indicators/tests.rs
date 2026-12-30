use ob_gui_api::{Face, Tallies, TaskTally};
use ob_gui_views::ViewKey;
use ob_proto::gui::{Inbox, TaskStatus};
use pretty_assertions::assert_eq;
use serde_json::json;

use super::{Body, Held, Kind, Line, Mark, Watch, body, indicators};

#[test]
fn feedback_counts_what_is_undecided_then_ticks() {
    let got = [(2, 1), (0, 3)].map(|(feedback_open, feedback_settled)| {
        let face = Face {
            tallies: Tallies {
                feedback_open,
                feedback_settled,
                ..Tallies::default()
            },
            ..Face::default()
        };
        let [.., last] = indicators(&face);

        (last.kind, last.mark, last.count)
    });

    assert_eq!(
        got,
        [
            (Kind::Feedback, Mark::Open, 2),
            (Kind::Feedback, Mark::Done, 0)
        ]
    );
}

#[test]
fn each_indicator_takes_its_mark_and_count_from_the_face() {
    let tallies = |inbox_stuck, left, blocked, acs_open, acs_settled| Tallies {
        inbox_stuck,
        left,
        blocked,
        acs_open,
        acs_settled,
        ..Tallies::default()
    };
    let cases = [
        (0, None, tallies(0, 0, 0, 0, 0), [(Mark::Nothing, 0); 4]),
        (
            2,
            Some((1, 4)),
            tallies(0, 2, 1, 3, 1),
            [
                (Mark::Open, 2),
                (Mark::Blocked, 3),
                (Mark::Open, 3),
                (Mark::Nothing, 0),
            ],
        ),
        (
            3,
            Some((2, 3)),
            tallies(1, 0, 1, 0, 2),
            [
                (Mark::Stuck, 3),
                (Mark::Blocked, 1),
                (Mark::Done, 0),
                (Mark::Nothing, 0),
            ],
        ),
        (
            0,
            Some((3, 3)),
            tallies(0, 0, 0, 0, 0),
            [
                (Mark::Nothing, 0),
                (Mark::Done, 0),
                (Mark::Nothing, 0),
                (Mark::Nothing, 0),
            ],
        ),
    ];

    for (inbox, tally, tallies, want) in cases {
        let face = Face {
            inbox,
            task_tally: tally.map(|(done, total)| TaskTally { done, total }),
            tallies,
            ..Face::default()
        };
        let got = indicators(&face).map(|one| (one.mark, one.count));

        assert_eq!(got, want, "{tallies:?}");
    }
}

fn line(mark: Mark, title: &str, note: Option<&str>) -> Line {
    Line {
        mark,
        title: title.to_owned(),
        note: note.map(str::to_owned),
    }
}

#[test]
fn the_inbox_lists_unread_first_with_category_and_age() {
    let inbox: Inbox = serde_json::from_value(json!({"ws": "w", "events": [
        {"category": "info", "summary": "main\u{1b}is red", "ageSecs": 30, "read": false, "stuck": true},
        {"category": "ci-failure", "summary": "auth failed", "ageSecs": 840, "read": false, "stuck": false},
        {"category": "check-result", "summary": "31 passed", "ageSecs": 7200, "read": true, "stuck": false},
    ]}))
    .unwrap();
    let held = Held {
        inbox: Some(Ok(inbox)),
        tasks: None,
        feedback: None,
    };

    assert_eq!(
        body(Kind::Inbox, &held),
        Body::Listed(vec![
            (
                "Unread",
                vec![
                    line(
                        Mark::Stuck,
                        "main is red",
                        Some("info · just now · never reached it")
                    ),
                    line(Mark::Open, "auth failed", Some("ci-failure · 14m ago")),
                ]
            ),
            (
                "Earlier",
                vec![line(
                    Mark::Nothing,
                    "31 passed",
                    Some("check-result · 2h ago")
                )]
            ),
        ])
    );
}

fn status() -> Held {
    let status: TaskStatus = serde_json::from_value(json!({
        "ws": "w",
        "left": [
            {"id": 1, "title": "Store", "kind": "impl", "started": true, "failed": false, "waitingOn": []},
            {"id": 2, "title": "Commit", "kind": "commit", "started": false, "failed": false, "waitingOn": [1, 9]},
        ],
        "blocked": [{"id": 3, "title": "CI", "kind": "ci", "note": "needs a token"}],
        "acs": {
            "met": [{"id": 4, "title": "A", "kind": "ac"}],
            "skipped": [{"id": 5, "title": "B", "kind": "ac", "note": "moved"}],
            "open": [{"id": 6, "title": "C", "kind": "ac"}],
        },
    }))
    .unwrap();

    Held {
        tasks: Some(Ok(status)),
        inbox: None,
        feedback: None,
    }
}

#[test]
fn tasks_say_what_each_waits_on() {
    assert_eq!(
        body(Kind::Tasks, &status()),
        Body::Listed(vec![
            (
                "Left",
                vec![
                    line(Mark::Open, "Store", Some("in progress")),
                    line(Mark::Open, "Commit", Some("waits on Store, #9")),
                ]
            ),
            (
                "Blocked",
                vec![line(Mark::Blocked, "CI", Some("needs a token"))]
            ),
        ])
    );
}

#[test]
fn criteria_are_open_skipped_with_a_note_or_met() {
    assert_eq!(
        body(Kind::Criteria, &status()),
        Body::Listed(vec![
            ("Open", vec![line(Mark::Open, "C", None)]),
            ("Skipped", vec![line(Mark::Blocked, "B", Some("moved"))]),
            ("Met", vec![line(Mark::Done, "A", None)]),
        ])
    );
}

#[test]
fn a_reply_shows_only_in_its_own_workspace() {
    let mut watch = Watch::default().retarget("w1");

    assert_eq!(watch.wanted(Kind::Inbox), ViewKey::Inbox("w1".to_owned()));
    assert!(!watch.read(&ViewKey::Inbox("w2".to_owned()), &Ok("{}".to_owned())));
    assert!(watch.read(
        &ViewKey::Inbox("w1".to_owned()),
        &Ok(r#"{"ws":"w1","events":[]}"#.to_owned())
    ));
    let nothing = Body::Empty("Nothing has been sent to this agent.");
    assert_eq!(watch.shown("w1", Kind::Inbox), Some((Kind::Inbox, nothing)));
    assert_eq!(watch.shown("w2", Kind::Inbox), None);
    assert_eq!(
        watch.retarget("w2").shown("w2", Kind::Inbox),
        Some((Kind::Inbox, Body::Loading))
    );
}

#[test]
fn an_unread_view_is_loading() {
    assert_eq!(body(Kind::Inbox, &Held::default()), Body::Loading);
}
