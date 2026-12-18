//! Selection, copy and scrollback through the screen.

use ob_terminal::{
    CellPoint, CellSide, Highlight, Screen, ScreenConfig, ScrollBy, Scrollback, SelectionKind,
};
use pretty_assertions::assert_eq;

fn screen(columns: usize, rows: usize) -> Screen {
    Screen::new(columns, rows, ScreenConfig::default())
}

const fn cell(row: usize, column: usize) -> CellPoint {
    CellPoint { row, column }
}

fn select(term: &mut Screen, kind: SelectionKind, from: CellPoint, to: CellPoint) {
    term.begin_selection(kind, from, CellSide::Left);
    term.update_selection(to, CellSide::Right);
}

fn row_text(term: &Screen, row: usize) -> String {
    term.snapshot()
        .lines
        .get(row)
        .map_or_default(|runs| runs.iter().map(|run| run.text.as_str()).collect())
}

#[test]
fn selection_copies_by_cell_word_line_and_block() {
    let cases = [
        (
            "drag",
            SelectionKind::Simple,
            cell(0, 0),
            cell(0, 4),
            "hello",
        ),
        (
            "double click",
            SelectionKind::Word,
            cell(0, 7),
            cell(0, 7),
            "world",
        ),
        (
            "triple click",
            SelectionKind::Line,
            cell(0, 3),
            cell(0, 3),
            "hello world\n",
        ),
        (
            "across rows",
            SelectionKind::Simple,
            cell(0, 6),
            cell(1, 2),
            "world\nabc",
        ),
        (
            "block",
            SelectionKind::Block,
            cell(0, 1),
            cell(1, 2),
            "el\nbc",
        ),
    ];
    for (name, kind, from, to, expected) in cases {
        let mut term = screen(20, 3);
        term.feed(b"hello world\r\nabcdef");

        select(&mut term, kind, from, to);

        assert_eq!(term.selected_text().as_deref(), Some(expected), "{name}");
    }
}

#[test]
fn a_wrapped_line_copies_without_a_break() {
    let mut term = screen(5, 3);
    term.feed(b"abcdefgh");

    select(&mut term, SelectionKind::Simple, cell(0, 0), cell(1, 2));

    assert_eq!(term.selected_text().as_deref(), Some("abcdefgh"));
}

#[test]
fn there_is_no_text_without_a_selection_and_none_after_clearing() {
    let mut term = screen(10, 2);
    term.feed(b"hello");
    assert_eq!(term.selected_text(), None);

    select(&mut term, SelectionKind::Simple, cell(0, 0), cell(0, 4));
    term.clear_selection();

    assert_eq!(
        (term.selected_text(), term.snapshot().selection),
        (None, vec![])
    );
}

#[test]
fn the_snapshot_marks_the_selected_cells_of_each_row() {
    let mut term = screen(10, 3);
    term.feed(b"hello\r\nworld\r\nagain");

    select(&mut term, SelectionKind::Simple, cell(0, 3), cell(2, 1));
    let simple = term.snapshot().selection;
    select(&mut term, SelectionKind::Block, cell(0, 1), cell(2, 3));
    let block = term.snapshot().selection;

    let span = |row, start_column, end_column| Highlight {
        row,
        start_column,
        end_column,
    };
    assert_eq!(simple, vec![span(0, 3, 10), span(1, 0, 10), span(2, 0, 2)]);
    assert_eq!(block, vec![span(0, 1, 4), span(1, 1, 4), span(2, 1, 4)]);
}

#[test]
fn scrolling_moves_the_viewport_through_the_history() {
    let mut term = screen(10, 3);
    term.feed(b"l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6");
    assert_eq!(
        term.scrollback(),
        Scrollback {
            offset: 0,
            history: 3
        }
    );
    assert_eq!(row_text(&term, 0), "l4");

    term.scroll(ScrollBy::Lines(2));
    assert_eq!(
        (term.scrollback().offset, row_text(&term, 0)),
        (2, "l2".to_owned())
    );

    term.scroll(ScrollBy::Top);
    assert_eq!(
        (term.scrollback().offset, row_text(&term, 0)),
        (3, "l1".to_owned())
    );

    term.scroll(ScrollBy::PageDown);
    assert_eq!(term.scrollback().offset, 0);

    term.scroll(ScrollBy::PageUp);
    term.scroll(ScrollBy::Bottom);
    assert_eq!(
        (term.scrollback().offset, row_text(&term, 0)),
        (0, "l4".to_owned())
    );
}

#[test]
fn a_selection_follows_its_text_through_scrolling_and_new_output() {
    let mut term = screen(10, 3);
    term.feed(b"l1\r\nl2\r\nl3");
    select(&mut term, SelectionKind::Simple, cell(1, 0), cell(1, 1));

    term.feed(b"\r\nl4");
    let after_output = (term.selected_text(), term.snapshot().selection);
    term.scroll(ScrollBy::Lines(1));
    let after_scroll = term.snapshot().selection;

    assert_eq!(after_output.0.as_deref(), Some("l2"));
    assert_eq!(
        after_output.1,
        vec![Highlight {
            row: 0,
            start_column: 0,
            end_column: 2
        }]
    );
    assert_eq!(
        after_scroll,
        vec![Highlight {
            row: 1,
            start_column: 0,
            end_column: 2
        }]
    );
}

#[test]
fn a_selection_point_outside_the_grid_is_clamped() {
    let mut term = screen(10, 2);
    term.feed(b"hello");

    select(&mut term, SelectionKind::Simple, cell(0, 0), cell(0, 50));

    assert_eq!(term.selected_text().as_deref(), Some("hello"));
}

#[test]
fn a_huge_scroll_request_lands_at_the_end_of_the_history() {
    let mut term = screen(10, 2);
    term.feed(b"l1\r\nl2\r\nl3\r\nl4");

    term.scroll(ScrollBy::Lines(i32::MAX));
    let top = term.scrollback();
    term.scroll(ScrollBy::Lines(i32::MIN));

    assert_eq!(
        (top, term.scrollback().offset),
        (
            Scrollback {
                offset: 2,
                history: 2
            },
            0
        )
    );
}
