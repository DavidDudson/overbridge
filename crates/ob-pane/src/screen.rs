//! Drawing: the frame that replaces the screen, and the dim rounded box around a pane (`frame`, `boxTop`, `boxRow` of `src/term.ts`).

use ob_termtext::{Color, bold, colorize, fit, text_width};

const ESC: char = '\u{1b}';
const RESET: &str = "\u{1b}[0m";

/// The alternate screen, no cursor, and mouse reporting on.
pub const ENTER_SCREEN: &str = "\u{1b}[?1049h\u{1b}[?25l\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h";

/// Everything `ENTER_SCREEN` set, undone.
pub const LEAVE_SCREEN: &str = "\u{1b}[?1002l\u{1b}[?1000l\u{1b}[?1006l\u{1b}[?25h\u{1b}[?1049l";

/// `row` without its colour and weight sequences.
fn plain(row: &str) -> String {
    let mut out = String::new();
    let mut rest = row;

    while let Some(start) = rest.find(ESC) {
        out.push_str(rest.get(..start).unwrap_or_default());

        let tail = rest.get(start..).unwrap_or_default();
        let sequence = tail
            .strip_prefix(ESC)
            .and_then(|after| after.strip_prefix('['));
        let digits = sequence.map_or(0, |after| {
            after
                .chars()
                .take_while(|letter| letter.is_ascii_digit() || *letter == ';')
                .count()
        });
        let closes = sequence
            .and_then(|after| after.get(digits..))
            .is_some_and(|after| after.starts_with('m'));

        if closes {
            // ESC, '[', the digits and the final 'm'
            rest = tail.get(digits.saturating_add(3)..).unwrap_or_default();
        } else {
            out.push(ESC);
            rest = tail.get(ESC.len_utf8()..).unwrap_or_default();
        }
    }

    out.push_str(rest);

    out
}

/// `row` padded with blanks to `width` columns, so it overwrites everything an earlier, longer row left on its line. The pad follows a colour
/// reset, so a style left open at the end of the row does not tint it. A full row is unchanged.
fn pad_row(row: &str, width: usize) -> String {
    let short = width.saturating_sub(text_width(&plain(row)));

    if short == 0 {
        return row.to_owned();
    }

    let reset = if row.contains(ESC) { RESET } else { "" };

    format!("{row}{reset}{}", " ".repeat(short))
}

/// Draw `rows` top-down in a `height`-row screen.
///
/// Rows are styled, at most `width` columns each, and padded to the full width; rows past
/// the end are blanked, so a shorter row or a shrinking list leaves nothing of the previous frame behind.
#[must_use]
pub fn frame(rows: &[String], height: usize, width: usize) -> String {
    (0..height)
        .map(|line| {
            format!(
                "{ESC}[{};1H{}",
                line.saturating_add(1),
                pad_row(rows.get(line).map_or("", String::as_str), width)
            )
        })
        .collect::<Vec<String>>()
        .concat()
}

fn edge(text: &str) -> String {
    colorize(text, Color::Grey)
}

fn rule(count: usize) -> String {
    "─".repeat(count)
}

/// The top border with `title` set into it. `width` is the full pane width.
#[must_use]
pub fn box_top(title: &str, width: usize) -> String {
    let label = if title.is_empty() {
        String::new()
    } else {
        format!(
            " {} ",
            fit(title, width.saturating_sub(6).max(1)).trim_end()
        )
    };
    let used = width.saturating_sub(3).saturating_sub(text_width(&label));

    format!(
        "{}{}{}",
        edge("╭─"),
        bold(&label),
        edge(&format!("{}╮", rule(used)))
    )
}

/// The divider between two parts of a pane.
#[must_use]
pub fn box_divider(width: usize) -> String {
    edge(&format!("├{}┤", rule(width.saturating_sub(2))))
}

/// The bottom border, with an optional `label` set into it in `color`.
#[must_use]
pub fn box_bottom(width: usize, label: &str, color: Color) -> String {
    if label.is_empty() {
        return edge(&format!("╰{}╯", rule(width.saturating_sub(2))));
    }

    let text = format!(
        " {} ",
        fit(label, width.saturating_sub(6).max(1)).trim_end()
    );
    let used = width.saturating_sub(3).saturating_sub(text_width(&text));

    format!(
        "{}{}{}",
        edge("╰─"),
        colorize(&text, color),
        edge(&format!("{}╯", rule(used)))
    )
}

/// A row of content (already styled, fitted to `width - 4`) between the side borders with one column of padding.
#[must_use]
pub fn box_row(content: &str) -> String {
    format!("{} {content} {}", edge("│"), edge("│"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_short_styled_row_is_padded_after_a_reset() {
        let rows = vec!["\u{1b}[7mab\u{1b}[0m".to_owned()];

        assert_eq!(
            frame(&rows, 2, 5),
            "\u{1b}[1;1H\u{1b}[7mab\u{1b}[0m\u{1b}[0m   \u{1b}[2;1H     "
        );
    }

    #[test]
    fn a_full_row_is_left_alone() {
        assert_eq!(frame(&["abc".to_owned()], 1, 3), "\u{1b}[1;1Habc");
    }

    #[test]
    fn the_box_edges_have_the_width_asked() {
        let strip = |text: &str| plain(text);

        assert_eq!(strip(&box_top("Requests", 20)), "╭─ Requests ───────╮");
        assert_eq!(strip(&box_divider(6)), "├────┤");
        assert_eq!(
            strip(&box_bottom(16, "2 waiting", Color::Yellow)),
            "╰─ 2 waiting ──╯"
        );
        assert_eq!(strip(&box_bottom(5, "", Color::Yellow)), "╰───╯");
        assert_eq!(strip(&box_row("hi")), "│ hi │");
    }
}
