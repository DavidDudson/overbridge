//! The pane over a fake host: refresh, start, silence and the clock are the host's, so no test touches a file or a child.

use std::collections::HashSet;

use ob_pane::{Flow, Input, Pane as _, Size};
use ob_proto::gui::WorkRow;
use ob_worklist::{Class, FrozenRow};
use ob_worklist_cmd::{Actions, Cache, Failure, REFRESH_MS, Refresher, Source, Worklist};
use pretty_assertions::assert_eq;
use serde_json::json;

const SIZE: Size = Size {
    height: 20,
    width: 100,
};

fn row(id: &str) -> Option<WorkRow> {
    serde_json::from_value(json!({
        "repo": "app", "title": format!("title {id}"), "url": format!("https://x.test/{id}"),
        "status": "todo", "labels": [], "blockedBy": [], "updatedAt": "2026-01-01", "id": id,
    }))
    .ok()
}

#[derive(Debug, Default)]
struct Fake {
    cache: Cache,
    now: i64,
    refreshes: Vec<bool>,
    finished: Option<Result<(), Failure>>,
    opened: Vec<String>,
    started: Vec<(String, String)>,
    start_error: Option<Failure>,
    frozen: Vec<FrozenRow>,
    thawed: Vec<String>,
}

impl Source for Fake {
    fn read(&mut self) -> Cache {
        self.cache.clone()
    }
    fn class_of(&self, _row: &WorkRow) -> Option<Class> {
        None
    }
    fn now_ms(&mut self) -> i64 {
        self.now
    }
    fn frozen(&mut self) -> Result<Vec<FrozenRow>, Failure> {
        Ok(self.frozen.clone())
    }
}

impl Refresher for Fake {
    fn begin_refresh(&mut self, force: bool) {
        self.refreshes.push(force);
    }
    fn poll_refresh(&mut self) -> Option<Result<(), Failure>> {
        self.finished.take()
    }
}

impl Actions for Fake {
    fn open(&mut self, url: &str) {
        self.opened.push(url.to_owned());
    }
    fn start(&mut self, repo: &str, id: &str) -> Result<(), Failure> {
        self.started.push((repo.to_owned(), id.to_owned()));
        self.start_error.clone().map_or(Ok(()), Err)
    }
    fn silence(&mut self, _url: &str, key: &str) -> String {
        format!("silenced {key}")
    }
    fn thaw(&mut self, ws: &str) -> Result<(), Failure> {
        self.thawed.push(ws.to_owned());
        self.frozen.retain(|row| row.ws != ws);
        Ok(())
    }
}

fn fake(now: i64, at: i64) -> Fake {
    Fake {
        cache: Cache {
            at,
            rows: [row("1"), row("2")].into_iter().flatten().collect(),
            notes: Vec::new(),
            silenced: HashSet::new(),
        },
        now,
        ..Fake::default()
    }
}

fn key(pane: &mut Worklist<Fake>, name: &str) -> Flow {
    pane.on_input(&Input::Key(name.to_owned()), SIZE)
}

fn screen(pane: &Worklist<Fake>) -> String {
    pane.render(SIZE).join("\n")
}

#[test]
fn a_stale_list_asks_for_one_refresh_and_a_failure_shows() {
    let mut pane = Worklist::new(fake(REFRESH_MS, 0));

    pane.tick();
    pane.tick();
    assert_eq!(pane.host().refreshes, vec![false]);
    assert!(screen(&pane).contains("refreshing…"));
    pane.host_mut().finished = Some(Err(Failure("gh down".to_owned())));
    pane.tick();
    assert!(screen(&pane).contains("error: gh down"));
}

#[test]
fn a_fresh_list_is_not_refreshed_and_r_forces_one() {
    let mut pane = Worklist::new(fake(10, 5));

    pane.tick();
    assert_eq!(pane.host().refreshes, Vec::<bool>::new());
    key(&mut pane, "r");
    assert_eq!(pane.host().refreshes, vec![true]);
}

#[test]
fn n_starts_the_ticket_after_the_screen_says_why_it_waits() {
    let mut pane = Worklist::new(fake(10, 5));

    assert_eq!(key(&mut pane, "n"), Flow::Work);
    assert!(screen(&pane).contains("starting app#"));
    pane.work();
    assert_eq!(pane.host().started.len(), 1);
    assert!(screen(&pane).contains("started app#"));
}

#[test]
fn a_failed_start_shows_the_error() {
    let mut host = fake(10, 5);

    host.start_error = Some(Failure("no slot".to_owned()));

    let mut pane = Worklist::new(host);

    key(&mut pane, "n");
    pane.work();
    assert!(screen(&pane).contains("error: no slot"));
}

#[test]
fn enter_opens_the_detail_and_o_opens_the_link() {
    let mut pane = Worklist::new(fake(10, 5));

    key(&mut pane, "enter");
    assert!(screen(&pane).contains("Ticket"));
    key(&mut pane, "o");
    assert_eq!(pane.host().opened.len(), 1);
    assert_eq!(key(&mut pane, "q"), Flow::Quit);
}

fn frozen_row(ws: &str) -> FrozenRow {
    FrozenRow {
        ws: ws.to_owned(),
        since: "2026-01-01T00:00:00Z".to_owned(),
        claims: vec!["app:feat".to_owned()],
        dropped: false,
        why: "frozen".to_owned(),
    }
}

#[test]
fn v_shows_the_frozen_workspaces_z_thaws_one_and_v_returns() {
    let mut host = fake(10, 5);

    host.frozen = vec![frozen_row("ws1"), frozen_row("ws2")];

    let mut pane = Worklist::new(host);

    key(&mut pane, "v");
    assert!(screen(&pane).contains("Frozen"));
    key(&mut pane, "j");
    assert_eq!(key(&mut pane, "z"), Flow::Work);
    assert!(screen(&pane).contains("thawing ws2…"));
    pane.work();
    assert_eq!(pane.host().thawed, vec!["ws2".to_owned()]);
    assert!(!screen(&pane).contains("ws2"));
    key(&mut pane, "v");
    assert!(screen(&pane).contains("Tickets"));
}

#[test]
fn q_quits_from_the_frozen_view() {
    let mut pane = Worklist::new(fake(10, 5));

    key(&mut pane, "v");
    assert_eq!(key(&mut pane, "q"), Flow::Quit);
}
