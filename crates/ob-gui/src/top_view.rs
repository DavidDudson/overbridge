//! The top pane as GPUI elements: the workspace's lineage, its buttons, the filter line and the worklist.
//!
//! Only layout and colour are decided here; every colour is a [`Token`] of the theme, and what each line says comes from the pane's
//! [`TopView`]. The token for a tone, a ticket's readiness and a button's colour name are pure functions, tested without a window.

use gpui::{
    InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::text;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{ButtonView, LineView, Ready, Sort, TicketView, Tone, TopView};

use crate::fonts::Typeset as _;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const DOT: f32 = 8.0;

/// The colour of a lineage line.
pub(crate) const fn tone_token(tone: Tone) -> Token {
    match tone {
        Tone::Merged => Token::Accent,
        Tone::Good => Token::Success,
        Tone::Bad => Token::Danger,
        Tone::Warn => Token::Warning,
        Tone::Muted => Token::MutedForeground,
    }
}

/// The colour of a ticket's dot: ready to start, in progress, or blocked.
pub(crate) const fn ready_token(ready: Ready) -> Token {
    match ready {
        Ready::Yes => Token::Success,
        Ready::Wip => Token::Info,
        Ready::No => Token::Warning,
    }
}

/// The colour a button's status command named; the plain text colour for a name the pane does not know.
pub(crate) fn color_token(name: Option<&str>) -> Token {
    match name {
        Some("red") => Token::Danger,
        Some("green") => Token::Success,
        Some("yellow") => Token::Warning,
        Some("blue") => Token::Info,
        Some("purple") => Token::Accent,
        Some("cyan") => Token::Link,
        Some("grey") => Token::MutedForeground,
        Some(_) | None => Token::Foreground,
    }
}

const fn sort_name(sort: Sort) -> &'static str {
    match sort {
        Sort::Ranked => "rank",
        Sort::Epic => "epic",
        Sort::Priority => "priority",
        Sort::Item => "item",
    }
}

fn paint(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn line(row: &LineView, theme: &Theme) -> impl IntoElement {
    let badges = row.badges.join(" · ");

    div()
        .flex()
        .gap(px(GAP))
        .child(
            div()
                .text_color(paint(theme, tone_token(row.tone)))
                .child(row.label.clone()),
        )
        .child(
            div()
                .text_color(paint(theme, Token::MutedForeground))
                .child(badges),
        )
}

fn button(item: &ButtonView, theme: &Theme) -> impl IntoElement {
    let digit = item
        .digit
        .map_or_else(String::new, |digit| format!("[{digit}] "));

    div()
        .px(px(GAP))
        .border_1()
        .border_color(paint(theme, Token::Border))
        .text_color(paint(theme, color_token(item.color.as_deref())))
        .child(format!("{digit}{}", item.text))
}

fn filter_line(view: &TopView, theme: &Theme) -> impl IntoElement {
    let cursor = if view.editing { "▏" } else { "" };
    let token = if view.editing {
        Token::Accent
    } else {
        Token::MutedForeground
    };

    div()
        .flex()
        .gap(px(GAP))
        .text_color(paint(theme, token))
        .child(format!("/ {}{cursor}", view.filter))
        .child(format!("sort: {}", sort_name(view.sort)))
}

fn ticket(row: &TicketView, selected: bool, theme: &Theme) -> impl IntoElement {
    let background = if selected {
        Token::Selection
    } else {
        Token::Background
    };
    let priority = row
        .priority
        .map_or_else(String::new, |level| format!("p{level}"));

    div()
        .flex()
        .items_center()
        .gap(px(GAP))
        .px(px(PAD))
        .bg(paint(theme, background))
        .child(
            div()
                .flex_none()
                .size(px(DOT))
                .rounded_full()
                .bg(paint(theme, ready_token(row.ready))),
        )
        .child(div().flex_none().child(row.id.clone()))
        .child(div().flex_1().truncate().child(row.title.clone()))
        .child(
            div()
                .flex_none()
                .text_color(paint(theme, Token::MutedForeground))
                .child(format!("{} {priority}", row.epic)),
        )
}

fn notes(view: &TopView, note: Option<&str>, theme: &Theme) -> impl IntoElement {
    let rows: Vec<_> = view
        .notes
        .iter()
        .map(String::as_str)
        .chain(note)
        .map(|text| {
            div()
                .text_color(paint(theme, Token::Warning))
                .child(text.to_owned())
        })
        .collect();

    div().flex().flex_col().px(px(PAD)).children(rows)
}

/// The pane for `view`. `scroll` follows the ticket list so the cursor's row stays in view.
pub(crate) fn top(
    view: &TopView,
    note: Option<&str>,
    scroll: &ScrollHandle,
    theme: &Theme,
) -> impl IntoElement {
    let rows: Vec<_> = view
        .tickets
        .iter()
        .enumerate()
        .map(|(index, row)| ticket(row, view.selected == Some(index), theme))
        .collect();
    let empty = rows.is_empty().then(|| {
        div()
            .px(px(PAD))
            .text_color(paint(theme, Token::MutedForeground))
            .child("no tickets")
    });

    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .size_full()
        .py(px(PAD))
        .children(
            view.headline
                .clone()
                .map(|text| div().px(px(PAD)).typeset(text::LABEL_STRONG).child(text)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .px(px(PAD))
                .children(view.lines.iter().map(|row| line(row, theme))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(GAP))
                .px(px(PAD))
                .children(view.buttons.iter().map(|item| button(item, theme))),
        )
        .child(div().px(px(PAD)).child(filter_line(view, theme)))
        .child(
            div()
                .id("tickets")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(rows)
                .children(empty),
        )
        .child(notes(view, note, theme))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_line_tone_has_its_colour() {
        let table = [
            (Tone::Merged, Token::Accent),
            (Tone::Good, Token::Success),
            (Tone::Bad, Token::Danger),
            (Tone::Warn, Token::Warning),
            (Tone::Muted, Token::MutedForeground),
        ];
        for (tone, want) in table {
            assert_eq!(tone_token(tone), want);
        }
    }

    #[test]
    fn a_ticket_dot_shows_ready_wip_or_blocked() {
        let table = [
            (Ready::Yes, Token::Success),
            (Ready::Wip, Token::Info),
            (Ready::No, Token::Warning),
        ];
        for (ready, want) in table {
            assert_eq!(ready_token(ready), want);
        }
    }

    #[test]
    fn a_button_colour_name_maps_to_a_token_and_an_unknown_one_is_plain() {
        let table = [
            (Some("red"), Token::Danger),
            (Some("green"), Token::Success),
            (Some("yellow"), Token::Warning),
            (Some("blue"), Token::Info),
            (Some("purple"), Token::Accent),
            (Some("cyan"), Token::Link),
            (Some("grey"), Token::MutedForeground),
            (Some("magenta"), Token::Foreground),
            (None, Token::Foreground),
        ];
        for (name, want) in table {
            assert_eq!(color_token(name), want);
        }
    }
}
