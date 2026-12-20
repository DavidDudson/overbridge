//! The rounded, dim frame around a pane (`boxTop`, `boxDivider`, `boxBottom`, `boxRow` of `src/term.ts`).

use crate::color::{Color, bold, colorize};
use crate::width::{fit, text_width};

/// Columns the title or label cannot use: the corners, the rule beside it and its padding.
const LABEL_MARGIN: usize = 6;
/// Columns the rule shares with the corners and the label's lead.
const RULE_MARGIN: usize = 3;

fn edge(text: &str) -> String {
    colorize(text, Color::Grey)
}

fn rule(count: usize) -> String {
    "─".repeat(count)
}

/// ` text ` fitted to a frame `width` columns wide, or none for an empty text.
fn padded(text: &str, width: usize) -> String {
    if text.is_empty() {
        return String::new();
    }

    format!(
        " {} ",
        fit(text, width.saturating_sub(LABEL_MARGIN).max(1)).trim_end()
    )
}

/// The top border with `title` set into it in bold.
#[must_use]
pub fn box_top(title: &str, width: usize) -> String {
    let label = padded(title, width);
    let fill = rule(
        width
            .saturating_sub(RULE_MARGIN)
            .saturating_sub(text_width(&label)),
    );

    format!(
        "{}{}{}",
        edge("╭─"),
        bold(&label),
        edge(&format!("{fill}╮"))
    )
}

/// A rule across the frame.
#[must_use]
pub fn box_divider(width: usize) -> String {
    edge(&format!("├{}┤", rule(width.saturating_sub(2))))
}

/// The bottom border, with an optional `label` set into it in `color` (the caller's default for a message is yellow).
#[must_use]
pub fn box_bottom(width: usize, label: &str, color: Color) -> String {
    if label.is_empty() {
        return edge(&format!("╰{}╯", rule(width.saturating_sub(2))));
    }

    let text = padded(label, width);
    let fill = rule(
        width
            .saturating_sub(RULE_MARGIN)
            .saturating_sub(text_width(&text)),
    );

    format!(
        "{}{}{}",
        edge("╰─"),
        colorize(&text, color),
        edge(&format!("{fill}╯"))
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

    // Expected strings are what src/term.ts printed for the same inputs.
    #[test]
    fn borders_match_the_typescript() {
        let grey = "\u{1b}[38;5;245m";
        let reset = "\u{1b}[0m";
        let bold_on = "\u{1b}[1m";
        let cases = [
            (
                box_top("Workspaces", 30),
                format!("{grey}╭─{reset}{bold_on} Workspaces {reset}{grey}───────────────╮{reset}"),
            ),
            (
                box_top("", 10),
                format!("{grey}╭─{reset}{bold_on}{reset}{grey}───────╮{reset}"),
            ),
            (
                box_top("a very long title that cannot fit here", 14),
                format!("{grey}╭─{reset}{bold_on} a very … {reset}{grey}─╮{reset}"),
            ),
            (
                box_top("日本語", 12),
                format!("{grey}╭─{reset}{bold_on} 日本語 {reset}{grey}────╮{reset}"),
            ),
            (
                box_bottom(20, "", Color::Yellow),
                format!("{grey}╰──────────────────╯{reset}"),
            ),
            (
                box_bottom(30, "? keys · v1", Color::Grey),
                format!("{grey}╰─{reset}{grey} ? keys · v1 {reset}{grey}──────────────╯{reset}"),
            ),
            (
                box_bottom(14, "a long label that is cut", Color::Red),
                format!("{grey}╰─{reset}\u{1b}[31m a long … {reset}{grey}─╯{reset}"),
            ),
            (box_row("hi"), format!("{grey}│{reset} hi {grey}│{reset}")),
            (box_divider(10), format!("{grey}├────────┤{reset}")),
            (box_divider(1), format!("{grey}├┤{reset}")),
        ];

        for (got, want) in cases {
            assert_eq!(got, want);
        }
    }
}
