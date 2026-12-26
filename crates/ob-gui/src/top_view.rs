//! Every colour is a theme [`Token`], and each line's text comes from the pane's [`TopView`].

use gpui::{
    InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::{size, text};
use ob_gui_api::{StepList, Theme, Token};
use ob_gui_views::{ButtonView, LineView, Ready, Sort, TicketView, Tone, TopView};

use crate::fonts::Typeset as _;
use crate::step_list::rows as step_rows;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const DOT: f32 = 8.0;

pub(crate) const fn tone_token(tone: Tone) -> Token {
    match tone {
        Tone::Merged => Token::StageMerged,
        Tone::Good => Token::StatusDone,
        Tone::Bad => Token::StatusFailed,
        Tone::Warn => Token::StatusAttention,
        Tone::Muted => Token::InkMuted,
    }
}

/// Ready, in progress or blocked.
pub(crate) const fn ready_token(ready: Ready) -> Token {
    match ready {
        Ready::Yes => Token::StatusDone,
        Ready::Wip => Token::StatusRunning,
        Ready::No => Token::StatusAttention,
    }
}

/// The plain text colour for a name the pane does not know.
pub(crate) fn color_token(name: Option<&str>) -> Token {
    match name {
        Some("red") => Token::StatusFailed,
        Some("green") => Token::StatusDone,
        Some("yellow") => Token::StatusAttention,
        Some("blue") => Token::StatusRunning,
        Some("purple") => Token::StageMerged,
        Some("cyan") => Token::Ansi(6),
        Some("grey") => Token::InkMuted,
        Some(_) | None => Token::Ink,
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
                .text_color(paint(theme, Token::InkMuted))
                .child(badges),
        )
}

fn button(item: &ButtonView, down: bool, theme: &Theme) -> impl IntoElement {
    let digit = item
        .digit
        .map_or_else(String::new, |digit| format!("[{digit}] "));

    div()
        .px(px(GAP))
        .border_1()
        .border_color(paint(theme, Token::Edge))
        .text_color(paint(
            theme,
            if down {
                Token::InkMuted
            } else {
                color_token(item.color.as_deref())
            },
        ))
        .child(format!("{digit}{}", item.text))
}

fn filter_line(view: &TopView, theme: &Theme) -> impl IntoElement {
    let cursor = if view.editing { "▏" } else { "" };
    let token = if view.editing {
        Token::InkBright
    } else {
        Token::InkMuted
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
        Token::Selected
    } else {
        Token::Deck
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
                .text_color(paint(theme, Token::InkMuted))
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
                .text_color(paint(theme, Token::StatusAttention))
                .child(text.to_owned())
        })
        .collect();

    div().flex().flex_col().px(px(PAD)).children(rows)
}

/// What the pane draws besides its own view.
#[derive(Clone, Copy)]
pub(crate) struct Around<'a> {
    pub(crate) steps: Option<&'a StepList>,
    pub(crate) note: Option<&'a str>,
}

/// `scroll` keeps the cursor's row in view.
pub(crate) fn top(
    view: &TopView,
    around: Around<'_>,
    down: bool,
    scroll: &ScrollHandle,
    theme: &Theme,
) -> impl IntoElement {
    let steps = around.steps.map(|steps| {
        div()
            .id("steps")
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(f32::from(size::STEP_LIST)))
            .overflow_y_scroll()
            .px(px(PAD))
            .typeset(text::CAPTION)
            .child(
                div()
                    .text_color(paint(theme, Token::InkMuted))
                    .child(format!("Steps {}", steps.count())),
            )
            .child(step_rows(steps, theme))
    });
    let rows: Vec<_> = view
        .tickets
        .iter()
        .enumerate()
        .map(|(index, row)| ticket(row, view.selected == Some(index), theme))
        .collect();
    let empty = rows.is_empty().then(|| {
        div()
            .px(px(PAD))
            .text_color(paint(theme, Token::InkMuted))
            .child("No tickets")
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
                .children(view.buttons.iter().map(|item| button(item, down, theme))),
        )
        .children(steps)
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
        .child(notes(view, around.note, theme))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_line_tone_has_its_colour() {
        let table = [
            (Tone::Merged, Token::StageMerged),
            (Tone::Good, Token::StatusDone),
            (Tone::Bad, Token::StatusFailed),
            (Tone::Warn, Token::StatusAttention),
            (Tone::Muted, Token::InkMuted),
        ];
        for (tone, want) in table {
            assert_eq!(tone_token(tone), want);
        }
    }

    #[test]
    fn a_ticket_dot_shows_ready_wip_or_blocked() {
        let table = [
            (Ready::Yes, Token::StatusDone),
            (Ready::Wip, Token::StatusRunning),
            (Ready::No, Token::StatusAttention),
        ];
        for (ready, want) in table {
            assert_eq!(ready_token(ready), want);
        }
    }

    #[test]
    fn every_button_colour_name_looks_different() {
        let theme = Theme::darcula();
        let colours: std::collections::BTreeSet<u32> =
            ["red", "green", "yellow", "blue", "purple", "cyan", "grey"]
                .map(|name| theme.color(color_token(Some(name))).hex())
                .into();

        assert_eq!(colours.len(), 7);
    }

    #[test]
    fn a_button_colour_name_maps_to_a_token_and_an_unknown_one_is_plain() {
        let table = [
            (Some("red"), Token::StatusFailed),
            (Some("green"), Token::StatusDone),
            (Some("yellow"), Token::StatusAttention),
            (Some("blue"), Token::StatusRunning),
            (Some("purple"), Token::StageMerged),
            (Some("cyan"), Token::Ansi(6)),
            (Some("grey"), Token::InkMuted),
            (Some("magenta"), Token::Ink),
            (None, Token::Ink),
        ];
        for (name, want) in table {
            assert_eq!(color_token(name), want);
        }
    }
}
