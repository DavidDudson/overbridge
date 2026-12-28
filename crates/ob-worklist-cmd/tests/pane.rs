use std::collections::HashSet;

use ob_bindings::{BindingTarget, KeyBinding, Outcome};
use ob_decor::{Badge, ListDecor, RowDecor};
use ob_pane::{Flow, Input, Pane as _, Size};
use ob_proto::gui::{WorkRow, WorkStatus};
use ob_worklist::{Class, FrozenRow, Ranked};
use ob_worklist_cmd::{
    Actions, Bound, Cache, Decorate, Decorated, Failure, REFRESH_MS, Refresher, Source, Worklist,
};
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
    bindings: Vec<KeyBinding>,
    ran: Vec<(String, Option<String>)>,
    outcome: Option<Outcome>,
    decorated: Option<Decorated>,
    decorated_over: Vec<usize>,
}

impl Source for Fake {
    fn read(&mut self) -> Cache {
        self.cache.clone()
    }
    fn class_of(&self, _row: &WorkRow) -> Option<Class> {
        None
    }
    fn now_ms(&self) -> i64 {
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

impl Decorate for Fake {
    fn decorate(&mut self, list: &[Ranked]) -> Option<Decorated> {
        self.decorated_over.push(list.len());
        self.decorated.clone()
    }
}

impl Bound for Fake {
    fn bindings(&mut self, _reload: bool) -> (Vec<KeyBinding>, Option<String>) {
        (self.bindings.clone(), None)
    }
    fn target(&mut self, row: &WorkRow) -> BindingTarget {
        BindingTarget {
            item: Some(row.id.clone()),
            ..BindingTarget::default()
        }
    }
    fn begin(&mut self, binding: &KeyBinding, _target: &BindingTarget, input: Option<&str>) {
        self.ran
            .push((binding.label.clone(), input.map(str::to_owned)));
        self.outcome = Some(Outcome {
            ok: true,
            message: format!("{}: done", binding.label),
        });
    }
    fn poll_binding(&mut self) -> Option<Outcome> {
        self.outcome.take()
    }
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
    assert!(screen(&pane).contains("Iceboxed"));
    key(&mut pane, "j");
    assert_eq!(key(&mut pane, "z"), Flow::Work);
    assert!(screen(&pane).contains("thawing ws2…"));
    pane.work();
    assert_eq!(pane.host().thawed, vec!["ws2".to_owned()]);
    assert!(!screen(&pane).contains("ws2"));
    key(&mut pane, "v");
    assert!(screen(&pane).contains("Work"));
}

#[test]
fn q_quits_from_the_frozen_view() {
    let mut pane = Worklist::new(fake(10, 5));

    key(&mut pane, "v");
    assert_eq!(key(&mut pane, "q"), Flow::Quit);
}

fn binding(key: &str, label: &str, prompt: Option<&str>) -> KeyBinding {
    KeyBinding {
        key: key.to_owned(),
        label: label.to_owned(),
        run: Some("true".to_owned()),
        send: None,
        press: None,
        prompt: prompt.map(str::to_owned),
        to: None,
    }
}

#[test]
fn a_bound_key_runs_and_its_outcome_shows_on_the_next_tick() {
    let mut host = fake(10, 5);

    host.bindings = vec![binding("N", "note", None)];

    let mut pane = Worklist::new(host);

    let wide = Size {
        height: 20,
        width: 200,
    };

    assert!(pane.render(wide).join("\n").contains("N note"));
    key(&mut pane, "N");
    assert!(screen(&pane).contains("note…"));
    pane.tick();
    assert_eq!(pane.host().ran, vec![("note".to_owned(), None)]);
    assert!(screen(&pane).contains("note: done"));
}

#[test]
fn a_binding_with_a_prompt_takes_typed_text_before_it_runs() {
    let mut host = fake(10, 5);

    host.bindings = vec![binding("T", "sync", Some("which?"))];

    let mut pane = Worklist::new(host);

    key(&mut pane, "T");
    assert!(screen(&pane).contains("which?"));
    for typed in ["a", "b", "enter"] {
        key(&mut pane, typed);
    }
    assert_eq!(
        pane.host().ran,
        vec![("sync".to_owned(), Some("ab".to_owned()))]
    );
}

#[test]
fn decorator_columns_and_badges_show_and_a_failed_one_says_so() {
    let mut host = fake(10, 5);
    let mut decor = ListDecor::default();

    decor.columns.push("ci".to_owned());
    decor.rows.insert(
        "app#1".to_owned(),
        RowDecor {
            badges: vec![Badge {
                text: "PR #4".to_owned(),
                color: None,
            }],
            fields: vec![("ci".to_owned(), "pass".to_owned())],
        },
    );
    host.decorated = Some(Decorated {
        decor,
        error: Some("decorator lint: could not run: nope".to_owned()),
    });

    let mut pane = Worklist::new(host);

    pane.tick();

    let shown = screen(&pane);

    assert!(shown.contains("ci"));
    assert!(shown.contains("pass"));
    assert!(shown.contains("PR #4"));
    assert!(shown.contains("error: decorator lint: could not run: nope"));
    assert_eq!(pane.host().decorated_over, vec![2]);
}

fn in_progress(now: i64) -> Fake {
    let mut host = fake(now, 5);

    for row in &mut host.cache.rows {
        row.status = WorkStatus::InProgress;
    }

    host
}

#[test]
fn a_ticket_in_progress_spins_with_the_clock_not_the_cache() {
    let mut pane = Worklist::new(in_progress(1_000));
    let first = screen(&pane);

    pane.host_mut().now = 1_100;

    assert!(first.contains('⠋'));
    assert!(screen(&pane).contains('⠙'));
}

#[test]
fn only_a_list_that_shows_a_ticket_in_progress_is_animated() {
    assert!(!Worklist::new(fake(10, 5)).animated());

    for hides in ["enter", "v"] {
        let mut pane = Worklist::new(in_progress(10));

        assert!(pane.animated());
        key(&mut pane, hides);
        assert!(!pane.animated(), "{hides}");
    }
}
