use std::time::{Duration, Instant};

use ob_terminal::{
    Cursor, CursorShape, Intensity, Notice, Paint, Run, Screen, ScreenConfig, Style,
};
use pretty_assertions::assert_eq;

fn screen(columns: usize, rows: usize) -> Screen {
    Screen::new(columns, rows, ScreenConfig::default())
}

fn plain(column: usize, text: &str) -> Run {
    Run {
        column,
        width: text.chars().count(),
        text: text.to_owned(),
        style: Style::PLAIN,
    }
}

fn row_text(screen: &Screen, row: usize) -> String {
    screen
        .snapshot()
        .lines
        .get(row)
        .map_or_default(|runs| runs.iter().map(|run| run.text.as_str()).collect())
}

#[test]
fn the_plain_text_keeps_gaps_and_drops_empty_rows() {
    let mut term = screen(10, 3);

    term.feed(b"a\x1b[3Cb\r\n\r\nc  ");

    assert_eq!(term.snapshot().text().collect::<Vec<_>>(), ["a   b", "c"]);
}

#[test]
fn text_lands_in_one_plain_run_and_trailing_blanks_are_dropped() {
    let mut term = screen(10, 2);

    term.feed(b"hello");

    let snapshot = term.snapshot();
    assert_eq!(snapshot.lines, vec![vec![plain(0, "hello")], vec![]]);
    assert_eq!(
        snapshot.cursor,
        Some(Cursor {
            row: 0,
            column: 5,
            shape: CursorShape::Beam,
            blinking: true,
        })
    );
}

#[test]
fn a_program_can_ask_for_a_steady_shape_and_hand_it_back() {
    let mut term = screen(10, 1);
    let mut cursor_after = |bytes: &[u8]| {
        term.feed(bytes);
        term.snapshot()
            .cursor
            .map(|cursor| (cursor.shape, cursor.blinking))
    };

    assert_eq!(cursor_after(b"\x1b[2 q"), Some((CursorShape::Block, false)));
    assert_eq!(cursor_after(b"\x1b[0 q"), Some((CursorShape::Beam, true)));
}

#[test]
fn leaving_a_full_screen_program_keeps_the_beam_blinking() {
    let mut term = screen(10, 1);

    term.feed(b"\x1b[?12l\x1b[?25h");

    assert_eq!(
        term.snapshot().cursor.map(|cursor| cursor.blinking),
        Some(true)
    );
}

#[test]
fn colours_and_attributes_split_runs() {
    let mut term = screen(20, 1);

    term.feed(b"a\x1b[1;31mb\x1b[0m\x1b[38;2;1;2;3mc\x1b[7md");

    let line = term.snapshot().lines.remove(0);
    let styles: Vec<(String, Paint, Paint, Intensity)> = line
        .iter()
        .map(|run| {
            (
                run.text.clone(),
                run.style.foreground,
                run.style.background,
                run.style.intensity,
            )
        })
        .collect();
    assert_eq!(
        styles,
        vec![
            (
                "a".to_owned(),
                Paint::Foreground,
                Paint::Background,
                Intensity::Normal
            ),
            (
                "b".to_owned(),
                Paint::Indexed(1),
                Paint::Background,
                Intensity::Bold
            ),
            (
                "c".to_owned(),
                Paint::Rgb {
                    red: 1,
                    green: 2,
                    blue: 3
                },
                Paint::Background,
                Intensity::Normal
            ),
            (
                "d".to_owned(),
                Paint::Background,
                Paint::Rgb {
                    red: 1,
                    green: 2,
                    blue: 3
                },
                Intensity::Normal
            ),
        ]
    );
}

#[test]
fn a_wide_character_takes_two_columns_and_no_spacer_text() {
    let mut term = screen(10, 1);

    term.feed("a\u{4e16}b".as_bytes());

    let line = term.snapshot().lines.remove(0);
    assert_eq!(
        line,
        vec![Run {
            column: 0,
            width: 4,
            text: "a\u{4e16}b".to_owned(),
            style: Style::PLAIN
        }]
    );
}

#[test]
fn clearing_and_homing_repaints_from_the_top() {
    let mut term = screen(10, 2);
    term.feed(b"old\r\nlines");

    term.feed(b"\x1b[2J\x1b[Hnew");

    assert_eq!(
        (row_text(&term, 0), row_text(&term, 1)),
        ("new".to_owned(), String::new())
    );
}

#[test]
fn output_past_the_bottom_scrolls_the_top_row_off() {
    let mut term = screen(10, 2);

    term.feed(b"one\r\ntwo\r\nthree");

    assert_eq!(
        (row_text(&term, 0), row_text(&term, 1)),
        ("two".to_owned(), "three".to_owned())
    );
}

#[test]
fn a_hidden_cursor_is_reported_as_none() {
    let mut term = screen(10, 1);

    term.feed(b"\x1b[?25l");

    assert_eq!(term.snapshot().cursor, None);
}

#[test]
fn resize_keeps_the_text_and_reports_the_new_size() {
    let mut term = screen(10, 2);
    term.feed(b"abcdefghij");

    term.resize(20, 4);

    let snapshot = term.snapshot();
    assert_eq!(
        (snapshot.columns, snapshot.rows, snapshot.lines.len()),
        (20, 4, 4)
    );
    assert_eq!(row_text(&term, 0), "abcdefghij");
}

#[test]
fn a_zero_size_is_raised_to_one_cell() {
    let term = screen(0, 0);

    let snapshot = term.snapshot();

    assert_eq!((snapshot.columns, snapshot.rows), (1, 1));
}

#[test]
fn title_bell_and_device_queries_become_notices() {
    let mut term = screen(10, 1);

    term.feed(b"\x1b]0;shell\x07\x07\x1b[c");

    let notices = term.take_notices();
    assert_eq!(notices.first(), Some(&Notice::Title("shell".to_owned())));
    assert_eq!(notices.get(1), Some(&Notice::Bell));
    assert!(
        matches!(notices.get(2), Some(Notice::Reply(bytes)) if bytes.starts_with(b"\x1b[?")),
        "no device attributes reply in {notices:?}"
    );
    assert_eq!(term.take_notices(), vec![]);
}

#[test]
fn a_synchronized_update_is_held_until_its_end_or_its_deadline() {
    let mut term = screen(10, 1);

    term.feed(b"\x1b[?2026hheld");
    let held = row_text(&term, 0);
    let deadline = term.sync_deadline();
    let early = term.flush_sync_due(Instant::now());
    let late = term.flush_sync_due(Instant::now() + Duration::from_secs(60));

    assert_eq!(
        (held.as_str(), deadline.is_some(), early, late),
        ("", true, false, true)
    );
    assert_eq!(row_text(&term, 0), "held");
}

#[test]
fn a_reply_held_by_a_synchronized_update_is_returned_when_the_deadline_flushes_it() {
    let mut term = screen(10, 1);
    term.feed(b"\x1b[?2026h\x1b[5n");
    assert_eq!(term.take_notices(), vec![]);

    term.flush_sync_due(Instant::now() + Duration::from_secs(60));

    assert_eq!(
        term.take_notices(),
        vec![Notice::Reply(b"\x1b[0n".to_vec())]
    );
}

#[test]
fn a_flood_of_notices_never_evicts_a_reply_a_program_waits_on() {
    let mut term = screen(10, 1);
    term.feed(b"\x1b[5n");

    term.feed(&b"\x07".repeat(3000));

    let notices = term.take_notices();
    assert_eq!(
        (notices.len(), notices.first()),
        (1024, Some(&Notice::Reply(b"\x1b[0n".to_vec())))
    );
}
