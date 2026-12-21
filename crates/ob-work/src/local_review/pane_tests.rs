//! The pane's keys against a fake world: what each asks of the host and what the screen says after.

use std::cell::RefCell;
use std::collections::BTreeMap;

use ob_gui_diff::{Chunk, ChunkKind};
use ob_proto::gui::ReviewRow;
use pretty_assertions::assert_eq;

use super::list::Fault;
use super::pane::{After, Host, Job, Pane};
use super::step::Item;
use crate::tty::input::Input;

struct Fake {
    rows: Vec<ReviewRow>,
    heads: RefCell<BTreeMap<String, String>>,
    ran: RefCell<Vec<Job>>,
    answer: String,
}

impl Host for &Fake {
    fn rows(&self) -> Result<Vec<ReviewRow>, Fault> {
        Ok(self.rows.clone())
    }

    fn mark(&self, _ws: &str) -> Option<(BTreeMap<String, String>, String)> {
        Some((
            self.heads.borrow().clone(),
            "2026-12-11T09:00:00Z".to_owned(),
        ))
    }

    fn load(&self, _ws: &str) -> Vec<Item> {
        vec![Item::hunk(Chunk {
            repo: "app".to_owned(),
            file: "a.ts".to_owned(),
            kind: ChunkKind::Hunk,
            header: "@@ -1 +1 @@".to_owned(),
            lines: vec!["+x".to_owned()],
            new_start: 1,
            new_end: 1,
        })]
    }

    fn run(&self, job: &Job) -> String {
        self.ran.borrow_mut().push(job.clone());

        self.answer.clone()
    }

    fn now_ms(&self) -> i64 {
        0
    }
}

fn fake(iceboxed: bool, answer: &str) -> Fake {
    Fake {
        rows: vec![ReviewRow {
            ws: "w1".to_owned(),
            summary: "s".to_owned(),
            since: "2026-12-11T09:00:00Z".to_owned(),
            claims: vec![],
            iceboxed,
            risks: vec![],
        }],
        heads: RefCell::new(BTreeMap::from([("app".to_owned(), "aaa".to_owned())])),
        ran: RefCell::new(Vec::new()),
        answer: answer.to_owned(),
    }
}

fn press(pane: &mut Pane<&Fake>, keys: &[&str]) {
    for key in keys {
        pane.input(&Input::Key((*key).to_owned()));

        if pane.take_job_pending() {
            pane.settle();
        }
    }
}

#[test]
fn approving_ships_once_and_the_row_leaves() {
    let world = fake(false, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter", "y"]);

    assert_eq!(
        *world.ran.borrow(),
        [Job::Deliver {
            ws: "w1".to_owned(),
            text: "/ship-pr".to_owned(),
            iceboxed: false,
            after: After::Approve {
                at: Some("2026-12-11T09:00:00Z".to_owned())
            },
        }]
    );
    assert_eq!(
        pane.lines(10, 60)
            .iter()
            .any(|line| line.contains("0 awaiting")),
        true
    );
}

#[test]
fn a_moved_head_refuses_the_approval() {
    let world = fake(false, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter"]);
    world
        .heads
        .borrow_mut()
        .insert("app".to_owned(), "bbb".to_owned());
    press(&mut pane, &["y"]);

    assert_eq!(world.ran.borrow().len(), 0);
    assert_eq!(
        pane.lines(10, 100)
            .iter()
            .any(|line| line.contains("changed since this review opened")),
        true
    );
}

#[test]
fn a_failed_delivery_keeps_the_review_and_the_note() {
    let world = fake(true, "error: overbridge thaw failed: no");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter", "c", "f", "i", "x", "enter", "s"]);

    let screen = pane.lines(10, 100).join("\n");

    assert_eq!(world.ran.borrow().len(), 1);
    assert_eq!(screen.contains("error: overbridge thaw failed: no"), true);
    assert_eq!(screen.contains("1 note"), true);
}

#[test]
fn q_quits_the_list_but_only_goes_back_from_a_review() {
    let world = fake(false, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter"]);

    assert_eq!(pane.quits(&Input::Key("q".to_owned())), false);

    press(&mut pane, &["q"]);

    assert_eq!(pane.quits(&Input::Key("q".to_owned())), true);
}
