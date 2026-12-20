//! What each key does in the Tickets list, the detail and the repo prompt (the key functions of `src/worklist-run.ts`).

use ob_proto::gui::WorkRow;
use ob_worklist::{Ranked, SortState, rank};
use ob_worklist_cmd::{Effect, Tickets, pick_repo, repo_prompt};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn row(id: &str, extra: &Value) -> Option<WorkRow> {
    let mut base = json!({
        "repo": "app", "title": format!("title {id}"), "url": format!("https://x.test/{id}"),
        "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "2026-01-01", "id": id,
    });

    if let (Some(target), Some(more)) = (base.as_object_mut(), extra.as_object()) {
        target.extend(more.clone());
    }

    serde_json::from_value(base).ok()
}

fn list(rows: &[Option<WorkRow>]) -> Vec<Ranked> {
    let rows: Vec<WorkRow> = rows.iter().flatten().cloned().collect();

    rank(&rows, &|_| None)
}

fn press(pane: &mut Tickets, keys: &[&str], all: &[Ranked]) -> Vec<Effect> {
    keys.iter().map(|key| pane.press(key, all)).collect()
}

fn three() -> Vec<Ranked> {
    list(&[
        row("1", &json!({ "labels": ["p2"] })),
        row("2", &json!({ "labels": ["p0"] })),
        row("3", &json!({ "title": "other" })),
    ])
}

#[test]
fn movement_stays_inside_the_list() {
    let all = three();
    let mut pane = Tickets::default();

    press(&mut pane, &["j", "j", "j", "down"], &all);
    assert_eq!(pane.selected, 2);
    press(&mut pane, &["k", "up", "up"], &all);
    assert_eq!(pane.selected, 0);
    press(&mut pane, &["G"], &all);
    assert_eq!(pane.selected, 2);
    press(&mut pane, &["g"], &all);
    assert_eq!(pane.selected, 0);
}

#[test]
fn the_filter_is_typed_applied_and_cleared() {
    let all = three();
    let mut pane = Tickets::default();

    press(&mut pane, &["/", "o", "t", "h", "x", "backspace"], &all);
    assert_eq!((pane.typing, pane.filter.as_str()), (true, "oth"));
    press(
        &mut pane,
        &[
            "\u{7f}",
            "\u{8}",
            "backspace",
            "o",
            "t",
            "h",
            "e",
            "r",
            "enter",
        ],
        &all,
    );
    assert_eq!((pane.typing, pane.filter.as_str()), (false, "other"));
    assert_eq!(pane.visible(&all).len(), 1);
    press(&mut pane, &["escape"], &all);
    assert_eq!(pane.filter, "");
    press(&mut pane, &["/", "z", "escape"], &all);
    assert_eq!((pane.typing, pane.filter.as_str()), (false, ""));
}

#[test]
fn enter_opens_the_detail_and_n_starts_in_the_only_repo() {
    let all = three();
    let mut pane = Tickets::default();

    assert_eq!(press(&mut pane, &["enter"], &all), [Effect::None]);
    assert_eq!(pane.detail.as_deref(), Some("app#2"));
    assert_eq!(
        press(&mut pane, &["n"], &all),
        [Effect::Start {
            repo: "app".to_owned(),
            id: "2".to_owned(),
            key: "app#2".to_owned()
        }]
    );
    assert_eq!(pane.detail, None);
    press(&mut pane, &["l", "escape"], &all);
    assert_eq!(pane.detail, None);
}

#[test]
fn a_ticket_in_several_repos_asks_which() {
    let all = list(&[row("1", &json!({ "repos": ["web", "api"] }))]);
    let mut pane = Tickets::default();

    assert_eq!(press(&mut pane, &["n"], &all), [Effect::None]);
    assert_eq!(pane.message, "start app#1 in: 1 web  2 api   esc cancel");
    assert_eq!(
        press(&mut pane, &["3", "x"], &all),
        [Effect::None, Effect::None]
    );
    assert_eq!(pane.picking.as_deref(), Some("app#1"));
    assert_eq!(
        press(&mut pane, &["2"], &all),
        [Effect::Start {
            repo: "api".to_owned(),
            id: "1".to_owned(),
            key: "app#1".to_owned()
        }]
    );
    assert_eq!(pane.picking, None);
    press(&mut pane, &["n", "escape"], &all);
    assert_eq!((pane.picking.as_deref(), pane.message.as_str()), (None, ""));
}

#[test]
fn o_opens_the_link_or_says_why_it_cannot() {
    let all = list(&[row("1", &json!({ "url": "" })), row("2", &json!({}))]);
    let mut pane = Tickets::default();

    assert_eq!(
        press(&mut pane, &["j", "o"], &all),
        [Effect::None, Effect::Open("https://x.test/2".to_owned())]
    );
    press(&mut pane, &["k", "o"], &all);
    assert_eq!(
        pane.message,
        "app#1 has no link: set project-management.url in overbridge.yml"
    );
}

#[test]
fn keys_the_pane_does_not_bind_reach_the_bindings() {
    let all = three();
    let mut pane = Tickets::default();

    assert_eq!(
        press(&mut pane, &["T", "escape"], &all),
        [
            Effect::Bind {
                key: "T".to_owned(),
                chosen: Some("app#2".to_owned())
            },
            Effect::Bind {
                key: "escape".to_owned(),
                chosen: Some("app#2".to_owned())
            },
        ]
    );
    assert_eq!(
        press(&mut Tickets::default(), &["T"], &[]),
        [Effect::Bind {
            key: "T".to_owned(),
            chosen: None
        }]
    );
}

#[test]
fn quit_refresh_view_and_silence_are_effects() {
    let all = three();
    let mut pane = Tickets {
        message: "old".to_owned(),
        ..Tickets::default()
    };

    assert_eq!(
        press(&mut pane, &["r", "x", "v", "q"], &all),
        [
            Effect::Refresh,
            Effect::Silence {
                url: "https://x.test/2".to_owned(),
                key: "app#2".to_owned()
            },
            Effect::ShowFrozen,
            Effect::Quit,
        ]
    );
    assert_eq!(pane.message, "");
}

#[test]
fn s_steps_the_sort_and_keeps_the_cursor_on_its_ticket() {
    let all = three();
    let mut pane = Tickets::default();

    press(&mut pane, &["j", "s"], &all);
    assert_eq!(
        pane.sort,
        Some(SortState {
            column: "priority",
            desc: false
        })
    );
    assert_eq!(
        pane.visible(&all)
            .get(pane.selected)
            .map(|item| item.key.as_str()),
        Some("app#1")
    );
}

#[test]
fn digits_pick_only_the_offered_repos() {
    let repos = ["a", "b"];

    assert_eq!(pick_repo("2", &repos), Some("b"));
    assert_eq!(pick_repo("3", &repos), None);
    assert_eq!(pick_repo("0", &repos), None);
    assert_eq!(pick_repo("12", &repos), None);
    assert_eq!(
        repo_prompt("k", &repos),
        "start k in: 1 a  2 b   esc cancel"
    );
}

#[test]
fn the_cursor_stays_in_view_and_on_a_row() {
    let mut pane = Tickets::default();

    // a screen of 8 rows shows 3 tickets (5 rows of frame)
    for (selected, offset, len, want) in [
        (0, 0, 10, (0, 0)),
        (3, 0, 10, (3, 1)),
        (9, 1, 10, (9, 7)),
        (2, 5, 10, (2, 2)),
        (8, 6, 3, (2, 2)),
        (4, 0, 0, (0, 0)),
    ] {
        pane.selected = selected;
        pane.offset = offset;
        pane.settle(len, 8);
        assert_eq!(
            (pane.selected, pane.offset),
            want,
            "{selected} {offset} {len}"
        );
    }
}
