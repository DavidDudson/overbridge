//! The pane's keys against a fake world: what each asks of the host and what the screen says after.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use ob_diffview::{Chunk, ChunkKind};
use ob_proto::gui::ReviewRow;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::list::Fault;
use super::pane::{After, Host, Job, Pane};
use super::session;
use super::step::Item;
use crate::tty::Terminal;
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
        [
            Job::Deliver {
                ws: "w1".to_owned(),
                text: "/ship-pr".to_owned(),
                iceboxed: false,
                after: After::Approve {
                    at: Some("2026-12-11T09:00:00Z".to_owned())
                },
            },
            Job::Approved {
                ws: "w1".to_owned(),
                since: "2026-12-11T09:00:00Z".to_owned(),
            },
        ]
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

fn screen(pane: &mut Pane<&Fake>) -> String {
    pane.lines(10, 100).join("\n")
}

#[test]
fn a_sent_note_thaws_once_then_types_and_leaves_the_review() {
    let world = fake(true, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter", "c", "x", "enter", "s"]);

    assert_eq!(screen(&mut pane).contains("sent 1 note to w1"), true);
    assert_eq!(screen(&mut pane).contains("1 note\u{a0}"), false);

    press(&mut pane, &["c", "y", "enter", "s"]);

    let ran = world.ran.borrow();

    assert_eq!(ran.len(), 2);
    assert_eq!(matches!(ran[0], Job::Deliver { iceboxed: true, .. }), true);
    assert_eq!(
        matches!(
            ran[1],
            Job::Deliver {
                iceboxed: false,
                ..
            }
        ),
        true
    );
}

#[test]
fn a_key_while_a_job_runs_is_ignored() {
    let world = fake(false, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter"]);

    for key in ["y", "y"] {
        pane.input(&Input::Key(key.to_owned()));
    }

    pane.settle();

    // The one delivery and its recorded approval.
    assert_eq!(world.ran.borrow().len(), 2);
}

#[test]
fn list_keys_thaw_an_iceboxed_row_and_drop_a_mark() {
    let live = fake(false, "");
    let mut pane = Pane::new(&live);

    pane.reload();
    press(&mut pane, &["z"]);

    assert_eq!(live.ran.borrow().len(), 0);
    assert_eq!(
        screen(&mut pane).contains("w1 is not iceboxed. Its tab is open"),
        true
    );

    let iced = fake(true, "");
    let mut pane = Pane::new(&iced);

    pane.reload();
    press(&mut pane, &["z", "d"]);

    assert_eq!(
        *iced.ran.borrow(),
        [Job::Thaw("w1".to_owned()), Job::Clear("w1".to_owned())]
    );
}

#[test]
fn notes_survive_leaving_the_review_and_coming_back() {
    let world = fake(false, "");
    let mut pane = Pane::new(&world);

    pane.reload();
    press(&mut pane, &["enter", "c", "x", "enter", "q", "enter"]);

    assert_eq!(screen(&mut pane).contains("1 note"), true);
}

/// Hands the session one scripted read at a time; the input ends after the last.
struct Scripted(VecDeque<&'static [u8]>);

impl Terminal for Scripted {
    fn size(&self) -> (usize, usize) {
        (100, 24)
    }

    fn read(&mut self, wait: Duration) -> Option<Vec<u8>> {
        if wait.is_zero() {
            return Some(Vec::new());
        }

        self.0.pop_front().map(<[u8]>::to_vec)
    }

    fn write(&mut self, _frame: &str) {}
}

#[rstest]
#[case::approve_key_in_the_review(&[b"\r".as_slice(), b"\x1b[200~y\x1b[201~"])]
#[case::cut_between_reads(&[b"\r".as_slice(), b"\x1b[200~n\r", b"y\x1b[20", b"1~"])]
#[case::start_marker_cut(&[b"\r".as_slice(), b"\x1b[20", b"0~y\x1b[201~"])]
#[case::a_resize_inside_the_start_marker(&[b"\r".as_slice(), b"\x1b[20", b"", b"0~y\x1b[201~"])]
#[case::opening_and_approving_from_the_list(&[b"\x1b[200~\ry\x1b[201~".as_slice()])]
#[case::clearing_from_the_list(&[b"\x1b[200~d\x1b[201~".as_slice()])]
fn a_paste_never_acts_in_the_local_review(#[case] reads: &[&'static [u8]]) {
    let world = fake(false, "");

    session::run(
        &mut Pane::new(&world),
        &mut Scripted(reads.iter().copied().collect()),
    );

    assert_eq!(*world.ran.borrow(), []);
}

#[test]
fn a_paste_into_a_note_is_one_line_of_text() {
    let world = fake(false, "");

    session::run(
        &mut Pane::new(&world),
        &mut Scripted(VecDeque::from([
            b"\r".as_slice(),
            b"c",
            b"\x1b[200~fix\r\ny\x1b[201~",
            b"\r",
            b"s",
        ])),
    );

    assert_eq!(
        world
            .ran
            .borrow()
            .iter()
            .map(|job| matches!(job, Job::Deliver { text, .. } if text.contains("fix y")))
            .collect::<Vec<_>>(),
        [true]
    );
}
