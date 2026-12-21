//! The pane over a fake host: what a press asks of the machine, and what the pane shows while it waits.

use std::cell::RefCell;
use std::rc::Rc;

use ob_pane::{Flow, Input, Pane as _, Size};
use ob_top_cmd::{
    Actions, App, Done, Due, Failure, Job, Refresher, Rows, Snapshot, Source, TopPane,
};

#[derive(Default)]
struct World {
    snap: Option<Snapshot>,
    now: u64,
    begun: Vec<Job>,
    refreshes: Vec<bool>,
    fits: Vec<usize>,
    removed: u32,
    finished: Option<Done>,
    presses: Vec<String>,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<World>>);

impl Source for Fake {
    fn read(&mut self) -> Snapshot {
        self.0
            .borrow()
            .snap
            .clone()
            .unwrap_or_else(|| snapshot(&[], true))
    }
    fn now_ms(&self) -> u64 {
        self.0.borrow().now
    }
    fn due(&mut self, _last_reload: u64, _last_refresh: u64) -> Due {
        Due::Idle
    }
    fn presses(&mut self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut().presses)
    }
    fn last_log(&mut self, _app: &App) -> String {
        String::new()
    }
}

impl Refresher for Fake {
    fn begin_refresh(&mut self, force: bool) {
        self.0.borrow_mut().refreshes.push(force);
    }
    fn poll_refresh(&mut self) -> Option<Result<(), Failure>> {
        Some(Ok(()))
    }
}

impl Actions for Fake {
    fn begin(&mut self, job: &Job, _snap: &Snapshot) -> Result<(), Failure> {
        self.0.borrow_mut().begun.push(job.clone());

        Ok(())
    }
    fn poll(&mut self) -> Option<Done> {
        self.0.borrow_mut().finished.take()
    }
    fn open(&mut self, _url: &str) {}
    fn spawn(&mut self, _cmd: &[String]) -> bool {
        true
    }
    fn remove(&mut self) -> Option<String> {
        let mut world = self.0.borrow_mut();

        world.removed = world.removed.saturating_add(1);

        None
    }
}

impl Rows for Fake {
    fn fit_rows(&mut self, rows: usize) -> bool {
        self.0.borrow_mut().fits.push(rows);

        true
    }
}

const SIZE: Size = Size {
    height: 24,
    width: 100,
};

/// A workspace with one PR (in a stack of `stack`) and the cleanup button.
fn snapshot(stack: &[u64], draft: bool) -> Snapshot {
    let pr = serde_json::json!({
        "label": "o/r#5", "url": "https://g/5", "status": "mergeable",
        "pr": {"repo": "o/r", "number": 5, "title": "t", "draft": draft, "dir": "/w/r", "stack": stack, "claimed": true}
    });

    serde_json::from_value(serde_json::json!({
        "ws": "w", "dir": "/w", "links": [pr], "apps": [], "cleanup": true
    }))
    .unwrap_or_else(|_bad| unreachable_snapshot())
}

const fn unreachable_snapshot() -> Snapshot {
    Snapshot {
        ws: String::new(),
        dir: String::new(),
        links: Vec::new(),
        apps: Vec::new(),
        headline: None,
        title: None,
        usage: None,
        ide: None,
        editor: None,
        panes: None,
        back: None,
        cleanup: false,
        message: None,
        custom: Vec::new(),
    }
}

fn pane(stack: &[u64], draft: bool) -> (TopPane<Fake>, Rc<RefCell<World>>) {
    open(snapshot(stack, draft), false)
}

fn open(snap: Snapshot, panel: bool) -> (TopPane<Fake>, Rc<RefCell<World>>) {
    let world = Rc::new(RefCell::new(World {
        snap: Some(snap),
        ..World::default()
    }));
    let top = TopPane::new(Fake(Rc::clone(&world)), "w", panel, None);

    top.render(SIZE);

    (top, world)
}

fn key(top: &mut TopPane<Fake>, name: &str) -> Flow {
    top.on_input(&Input::Key(name.to_owned()), SIZE)
}

fn shown(top: &TopPane<Fake>) -> String {
    top.render(SIZE).join("\n")
}

#[test]
fn asks_the_daemon_to_ready_a_draft_and_shows_it_at_once() {
    let (mut top, world) = pane(&[], true);

    key(&mut top, "y");

    let begun = world.borrow().begun.clone();

    assert_eq!(begun.len(), 1);
    assert!(matches!(
        begun.first(),
        Some(Job::Ready { ready: true, .. })
    ));
    assert!(shown(&top).contains("marking PR #5 ready"));
}

#[test]
fn rebuilds_the_cache_once_a_pr_action_answers() {
    let (mut top, world) = pane(&[], true);

    key(&mut top, "y");
    world.borrow_mut().finished = Some(Done {
        job: Job::Ready {
            pr: top_target(&world),
            ready: true,
        },
        ok: true,
        message: "ready".to_owned(),
    });
    top.tick();

    assert_eq!(world.borrow().refreshes, vec![false, true]);
}

fn top_target(world: &Rc<RefCell<World>>) -> ob_top_cmd::PrTarget {
    world
        .borrow()
        .snap
        .as_ref()
        .and_then(|snap| snap.links.first())
        .and_then(|link| link.pr.as_ref())
        .map_or_else(
            || ob_top_cmd::PrTarget {
                repo: String::new(),
                number: 0,
                dir: String::new(),
                draft: false,
                stack: Vec::new(),
            },
            ob_top_cmd::Pr::target,
        )
}

#[test]
fn refuses_to_merge_one_layer_of_a_stack() {
    let (mut top, world) = pane(&[5, 6], false);

    key(&mut top, "m");

    assert_eq!(world.borrow().begun, Vec::<Job>::new());
    assert!(shown(&top).contains("a stacked PR: merge it from gh stack"));
}

#[test]
fn merges_a_single_pr_only_on_the_second_press() {
    let (mut top, world) = pane(&[], false);

    key(&mut top, "m");

    assert_eq!(world.borrow().begun, Vec::<Job>::new());

    world.borrow_mut().now = 4_000;
    key(&mut top, "m");

    assert!(matches!(world.borrow().begun.first(), Some(Job::Merge(_))));
}

#[test]
fn removes_the_workspace_on_the_second_cleanup_press_within_five_seconds() {
    let (mut top, world) = pane(&[], true);

    key(&mut top, "C");

    assert_eq!(world.borrow().removed, 0);
    assert!(shown(&top).contains("press Cleanup again within 5s to wipe w"));

    world.borrow_mut().now = 6_000;
    key(&mut top, "C");

    assert_eq!(world.borrow().removed, 0);

    world.borrow_mut().now = 7_000;
    key(&mut top, "C");

    assert_eq!(world.borrow().removed, 1);
}

#[test]
fn quits_on_q_and_never_refreshes_the_cache_in_the_explore_panel() {
    let (mut top, world) = open(snapshot(&[], true), true);

    assert_eq!(world.borrow().refreshes, Vec::<bool>::new());
    assert!(matches!(key(&mut top, "q"), Flow::Quit));
    assert_eq!(world.borrow().fits, Vec::<usize>::new());
}

#[test]
fn asks_the_multiplexer_for_its_rows_once() {
    let (mut top, world) = pane(&[], true);

    key(&mut top, "right");
    key(&mut top, "left");

    assert_eq!(world.borrow().fits.len(), 1);
}

#[test]
fn drops_the_keys_pasted_after_the_one_that_arms_a_confirmation() {
    let (mut top, _world) = pane(&[], true);

    assert_eq!(key(&mut top, "C"), Flow::DropRest);
}

#[test]
fn closes_when_a_key_from_outside_quits() {
    let (mut top, world) = pane(&[], true);

    world.borrow_mut().presses = vec!["q".to_owned()];
    top.tick();

    assert!(top.done());
}

#[test]
fn keeps_the_optimistic_paint_when_a_read_lands_while_an_action_runs() {
    let (mut top, _world) = pane(&[], true);

    assert!(shown(&top).contains("Ready"));

    key(&mut top, "y");

    assert!(shown(&top).contains("Draft"));

    top.woken();

    assert!(shown(&top).contains("Draft"));
}

#[test]
fn shows_no_control_character_from_a_pr_title() {
    let world = Rc::new(RefCell::new(World::default()));
    let mut snap = snapshot(&[], true);

    if let Some(pr) = snap.links.first_mut().and_then(|link| link.pr.as_mut()) {
        pr.title = "fix\u{1b}]0;owned\u{7} it".to_owned();
    }

    world.borrow_mut().snap = Some(snap);

    let top = TopPane::new(Fake(world), "w", false, None);
    let drawn = top.render(SIZE).join("\n");

    assert!(!drawn.contains("\u{1b}]"));
    assert!(!drawn.contains('\u{7}'));
}

#[test]
fn the_terminal_button_of_the_explore_panel_starts_a_pane_run() {
    let mut snap = snapshot(&[], true);

    snap.panes = Some(vec!["terminal".to_owned()]);

    let (mut top, world) = open(snap, true);

    key(&mut top, "t");

    assert_eq!(
        world.borrow().begun,
        vec![Job::Pane(ob_top_cmd::Pane::Terminal)]
    );
}
