use pretty_assertions::assert_eq;

use ob_gui_api::{Key, Modifiers};

use super::*;
use crate::comment_set::Pressed;

fn id() -> Id {
    ("w1".to_owned(), "plan".to_owned())
}

fn press(comments: &mut Comments, name: &str, modifiers: Modifiers) -> Pressed {
    let text = (name.len() == 1).then_some(name);
    let key = Key {
        name: name.to_owned(),
        modifiers,
    };

    comments.key(&id(), &key, text)
}

fn comment(comments: &mut Comments, blocks: &[&str], at: usize, body: &str) {
    comments.open(&id(), blocks, at);
    for letter in body.chars() {
        press(comments, &letter.to_string(), Modifiers::NONE);
    }
    press(comments, "enter", Modifiers::NONE);
}

fn held(comments: &Comments) -> Vec<(&str, bool)> {
    let held = comments.of(&id()).iter();

    held.map(|item| (item.body.as_str(), item.sent())).collect()
}

#[test]
fn a_document_splits_into_the_blocks_a_person_would_point_at() {
    let cases: [(&str, &[&str]); 8] = [
        (
            "- ```sh\n  ls\n  ```\n\none\n\ntwo",
            &["- ```sh\n  ls\n  ```", "one", "two"],
        ),
        ("- ```ls``` it\n\nnext", &["- ```ls``` it", "next"]),
        ("one\ntwo\n\nthree\n", &["one\ntwo", "three"]),
        ("# Title\nbody", &["# Title", "body"]),
        (
            "Steps:\n1. first\n   more\n2. second\n  - nested",
            &["Steps:", "1. first\n   more", "2. second\n  - nested"],
        ),
        ("- a\n\n  still a\n\nafter", &["- a\n\n  still a", "after"]),
        (
            "text\n```sh\nls\n\n- not an item\n```\nafter",
            &["text", "```sh\nls\n\n- not an item\n```", "after"],
        ),
        (
            "| a |\n|---|\n| 1 |\r\n\r\nend",
            &["| a |\n|---|\n| 1 |", "end"],
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(blocks(text), expected, "{text:?}");
    }
}

#[test]
fn the_agent_gets_the_file_each_quoted_block_and_its_comment() {
    let mut comments = Comments::default();
    let document = ["# Plan", "Add the\nstore"];
    comment(&mut comments, &document, 1, "why?");
    comment(&mut comments, &document, 0, "shorter");

    assert_eq!(
        comments.send(&id(), "/tmp/plan.md", &document[1..]),
        Some(
            "The user's comments on the document /tmp/plan.md. The text in brackets is quoted from it. \
             (1) [Add the store]: why? (2) (no longer in the document) [# Plan]: shorter"
                .to_owned()
        )
    );
}

#[test]
fn a_refused_send_keeps_the_comments_and_an_accepted_one_marks_them() {
    let mut comments = Comments::default();
    let document = ["a", "b"];
    comment(&mut comments, &document, 0, "one");
    assert_eq!(
        press(&mut comments, "enter", Modifiers::CTRL),
        Pressed::Send
    );
    assert!(comments.send(&id(), "f", &document).is_some());
    assert_eq!(comments.send(&id(), "f", &document), None);

    comments.settle(false);
    assert_eq!(held(&comments), [("one", false)]);

    assert!(comments.send(&id(), "f", &document).is_some());
    comment(&mut comments, &document, 1, "two");
    comments.settle(true);
    assert_eq!(held(&comments), [("one", true), ("two", false)]);
}

#[test]
fn a_block_holds_one_comment_which_changing_makes_unsent_again() {
    let mut comments = Comments::default();
    let document = ["same", "same"];
    comment(&mut comments, &document, 1, "a");
    comments.send(&id(), "f", &document);
    comments.settle(true);

    comment(&mut comments, &document, 1, "");
    assert_eq!(held(&comments), [("a", true)]);
    comment(&mut comments, &document, 1, "b");
    assert_eq!(held(&comments), [("ab", false)]);
    assert_eq!(
        comments
            .of(&id())
            .first()
            .map(|item| item.anchor.place(&document)),
        Some(Some(1))
    );

    comments.open(&id(), &document, 1);
    press(&mut comments, "backspace", Modifiers::NONE);
    press(&mut comments, "backspace", Modifiers::NONE);
    press(&mut comments, "enter", Modifiers::NONE);
    assert_eq!(held(&comments), []);
}

#[test]
fn a_comment_stays_editable_when_its_block_moves_or_goes() {
    let mut comments = Comments::default();
    comment(&mut comments, &["a"], 0, "x");

    comment(&mut comments, &["new", "a"], 1, "y");
    assert_eq!(held(&comments), [("xy", false)]);

    comments.reopen(&id(), 0);
    press(&mut comments, "backspace", Modifiers::NONE);
    press(&mut comments, "enter", Modifiers::NONE);
    assert_eq!(held(&comments), [("x", false)]);

    comments.reopen(&id(), 0);
    press(&mut comments, "backspace", Modifiers::NONE);
    press(&mut comments, "enter", Modifiers::NONE);
    assert_eq!(held(&comments), []);
}

#[test]
fn turning_picking_off_keeps_what_was_written() {
    let mut comments = Comments::default();
    comments.toggle_picking();
    comments.open(&id(), &["a"], 0);
    press(&mut comments, "x", Modifiers::NONE);
    comments.toggle_picking();

    assert_eq!(held(&comments), [("x", false)]);
}

#[test]
fn c_picks_and_escape_drops_the_draft_before_it_stops_picking() {
    let mut comments = Comments::default();
    press(&mut comments, "c", Modifiers::NONE);
    comments.open(&id(), &["a"], 0);
    press(&mut comments, "c", Modifiers::NONE);
    let written = comments.draft(&id()).map(|draft| draft.body.clone());
    press(&mut comments, "escape", Modifiers::NONE);
    let after = (comments.draft(&id()).is_some(), comments.picking());
    press(&mut comments, "escape", Modifiers::NONE);

    assert_eq!(
        (written, after, comments.picking()),
        (Some("c".to_owned()), (false, true), false)
    );
    assert_eq!(
        [
            press(&mut comments, "escape", Modifiers::NONE),
            press(&mut comments, "enter", Modifiers::CTRL),
            press(&mut comments, "c", Modifiers::CTRL),
        ],
        [Pressed::Ignored; 3]
    );
}
