use jiff::Timestamp;
use ob_gui_api::Activity;
use pretty_assertions::assert_eq;

use super::{Body, Panel, State, UNPLANNED, panel};
use crate::state_glyph::Glyph;

fn status(all: &str, left: &str) -> ob_proto::gui::TaskStatus {
    let json = format!(
        r#"{{"ws":"w","left":[{left}],"blocked":[],"acs":{{"met":[],"skipped":[],"open":[]}},"all":[{all}]}}"#
    );

    serde_json::from_str(&json).expect("a status")
}

fn at(time: &str) -> Timestamp {
    time.parse().expect("a time")
}

const ALL: &str = r#"
    {"id":1,"title":"Read","kind":"impl","result":"done"},
    {"id":2,"title":"Key","kind":"impl","startedAt":"2026-01-01T10:00:00Z"},
    {"id":3,"title":"Test","kind":"impl"},
    {"id":4,"title":"Lint","kind":"impl","result":"failed","note":"red"},
    {"id":5,"title":"CI","kind":"ci","result":"blocked","note":"no access"},
    {"id":6,"title":"Ack","kind":"ack","result":"skipped","note":"no review"},
    {"id":7,"title":"Merge","kind":"conflict","result":"obsolete"},
    {"id":8,"title":"Served","kind":"ac"}
"#;
const LEFT: &str = r#"
    {"id":2,"title":"Key","kind":"impl","started":true,"failed":false,"waitingOn":[]},
    {"id":3,"title":"Test","kind":"impl","started":false,"failed":false,"waitingOn":[2]}
"#;

type Shown = (State, String, Option<String>, bool);

fn listed(panel: Panel) -> [Vec<Shown>; 2] {
    let Body::Listed { tasks, criteria } = panel.body else {
        return [Vec::new(), Vec::new()];
    };

    [tasks, criteria].map(|rows| {
        rows.into_iter()
            .map(|row| (row.state, row.title, row.note, row.current))
            .collect()
    })
}

fn line(state: State, title: &str, note: Option<&str>) -> (State, String, Option<String>, bool) {
    (state, title.to_owned(), note.map(str::to_owned), false)
}

#[test]
fn every_state_has_its_row_and_criteria_stand_apart() {
    let read = status(ALL, LEFT);

    let shown = panel(Some(&read), Activity::Idle, at("2026-01-01T10:04:00Z"));

    assert_eq!(shown.head, "1 of 5");
    let mut key = line(State::InProgress, "Key", Some("4m"));
    key.3 = true;
    assert_eq!(
        listed(shown),
        [
            vec![
                line(State::Done, "Read", None),
                key,
                line(State::NotStarted, "Test", Some("waits on Key")),
                line(State::Failed, "Lint", Some("red")),
                line(State::WaitingOnOthers, "CI", Some("no access")),
                line(State::Skipped, "Ack", Some("no review")),
            ],
            vec![line(State::NotStarted, "Served", None)],
        ]
    );
}

#[test]
fn the_task_in_progress_waits_on_you_while_the_workspace_asks() {
    let read = status(ALL, LEFT);

    let [tasks, _] = listed(panel(
        Some(&read),
        Activity::Waiting,
        at("2026-01-01T10:04:00Z"),
    ));

    let mut key = line(State::WaitingOnYou, "Key", Some("waiting for your answer"));
    key.3 = true;
    assert_eq!(tasks.get(1), Some(&key));
}

#[test]
fn only_a_task_an_automated_message_opened_is_marked() {
    let read = status(
        r#"{"id":1,"title":"CI","kind":"ci","source":"ci:o/r#1","automated":true},
        {"id":2,"title":"Mine","kind":"ack","source":"message:1"},
        {"id":3,"title":"Added","kind":"impl"}"#,
        "",
    );

    let Body::Listed { tasks, .. } =
        panel(Some(&read), Activity::Idle, at("2026-01-01T10:00:00Z")).body
    else {
        panic!("no rows");
    };

    let got: Vec<_> = tasks.iter().map(|row| row.automated).collect();
    assert_eq!(got, [true, false, false]);
}

#[test]
fn without_a_list_the_panel_says_why() {
    let cases = [
        (None, "", Body::Said("Loading")),
        (Some(status("", "")), "No tasks yet", Body::Said(UNPLANNED)),
    ];
    for (read, head, body) in cases {
        let shown = panel(read.as_ref(), Activity::Idle, at("2026-01-01T10:00:00Z"));

        assert_eq!(
            shown,
            Panel {
                head: head.to_owned(),
                body
            }
        );
    }
}

#[test]
fn a_finished_list_counts_as_all_done() {
    let read = status(
        r#"{"id":1,"title":"Read","kind":"impl","result":"done"}"#,
        "",
    );

    let shown = panel(Some(&read), Activity::Idle, at("2026-01-01T10:00:00Z"));

    assert_eq!(shown.head, "All 1 done");
}

#[test]
fn a_row_says_what_raised_it() {
    let cases = [
        ("ci:o/app#41", "ci", "CI failure · o/app#41"),
        ("ci-failure:1700", "ci", "CI failure"),
        ("check:app:just test", "ci", "Check failure · app"),
        ("conflict:o/app#41", "conflict", "Conflict · o/app#41"),
        ("retarget:o/app#41", "conflict", "Retarget · o/app#41"),
        ("review:o/app#41", "ack", "Review comments · o/app#41"),
        ("m-17", "ack", "Message"),
        ("wait-3", "impl", "Inbox"),
    ];
    for (source, kind, want) in cases {
        let read = status(
            &format!(r#"{{"id":1,"title":"T","kind":"{kind}","source":"{source}"}}"#),
            "",
        );

        let Body::Listed { tasks, .. } =
            panel(Some(&read), Activity::Idle, at("2026-01-01T10:00:00Z")).body
        else {
            panic!("{source}: no list");
        };

        assert_eq!(tasks[0].from.as_deref(), Some(want), "{source}");
    }
}

#[test]
fn only_the_task_a_busy_agent_is_on_moves() {
    let read = status(ALL, LEFT);
    let cases = [
        (Activity::Busy, Glyph::Torch),
        (Activity::Idle, Glyph::Wrench),
        (Activity::Waiting, Glyph::Wheel),
    ];
    for (activity, glyph) in cases {
        let Body::Listed { tasks, .. } =
            panel(Some(&read), activity, at("2026-01-01T10:04:00Z")).body
        else {
            panic!("no list");
        };
        let drawn: Vec<Glyph> = tasks
            .iter()
            .filter(|row| row.current)
            .map(|row| row.glyph)
            .collect();

        assert_eq!(drawn, [glyph]);
    }
}
