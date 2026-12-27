//! The panel under the context header: lineage chips and buttons, steps, filter and sort, ticket rows. Every colour is a theme
//! [`Token`]; each line's text comes from the pane's [`TopView`], and a click is handed back as a [`Click`].

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::input::InputState;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{CiMark, StepList, Theme, Token};
use ob_gui_views::{Extent, LineView, Ready, Sort, TicketView, Tone, TopView};

use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::text_field::TextField;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::step_list::rows as step_rows;
use crate::top_host::Click;

/// The chips and buttons, the filter bar.
const BAR: u16 = size::PANE_HEADER;
const NOTE: u16 = text::CAPTION.line_height;

pub(crate) type OnClick = Rc<dyn Fn(Click, &mut Window, &mut App)>;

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
        Sort::Ranked => "Rank",
        Sort::Epic => "Epic",
        Sort::Priority => "Priority",
        Sort::Item => "Item",
    }
}

const fn ready_word(ready: Ready) -> &'static str {
    match ready {
        Ready::Yes => "Ready",
        Ready::Wip => "In progress",
        Ready::No => "Blocked",
    }
}

/// The step list's caption and one line a step, past `STEP_LIST` it scrolls.
fn steps_height(steps: usize) -> u16 {
    let lines = u16::try_from(steps).unwrap_or(u16::MAX).saturating_add(1);

    if steps == 0 {
        0
    } else {
        lines
            .saturating_mul(text::CAPTION.line_height)
            .min(size::STEP_LIST)
    }
}

/// What the panel needs under the header; the shell caps it.
pub(crate) fn height(extent: Extent, steps: usize) -> u16 {
    let links = if extent.links { BAR } else { 0 };
    let rows = u16::try_from(extent.tickets.max(1)).unwrap_or(u16::MAX);
    let notes = u16::try_from(extent.notes).unwrap_or(u16::MAX);
    let parts = [
        links,
        steps_height(steps),
        BAR,
        rows.saturating_mul(size::ROW),
        notes.saturating_mul(NOTE),
        space::S6,
    ];

    parts.into_iter().fold(0, u16::saturating_add)
}

fn paint(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn words(theme: &Theme, token: Token, text: impl Into<String>) -> Div {
    div()
        .flex_none()
        .text_color(paint(theme, token))
        .child(text.into())
}

fn dot(theme: &Theme, token: Token) -> Div {
    div()
        .flex_none()
        .size(px(f32::from(size::STATUS_MARK)))
        .rounded_full()
        .bg(paint(theme, token))
}

fn chip(theme: &Theme, token: Token, word: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(dot(theme, token))
        .child(words(theme, Token::Ink, word))
}

fn clicked(element: Stateful<Div>, click: Click, on_click: &OnClick) -> Stateful<Div> {
    let on_click = Rc::clone(on_click);

    element.on_click(move |_, window, cx| on_click(click, window, cx))
}

fn line(index: usize, row: &LineView, theme: &Theme, on_click: &OnClick) -> AnyElement {
    let facts: Vec<&str> = row
        .state
        .into_iter()
        .chain(row.badges.iter().map(String::as_str))
        .collect();
    let base = div()
        .id(("top-line", index))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .h(px(f32::from(size::CONTROL_BAR)))
        .px(px(f32::from(space::S8)))
        .border_1()
        .border_color(paint(theme, Token::Edge))
        .rounded(px(f32::from(radius::CONTROL)))
        .child(dot(theme, tone_token(row.tone)))
        .child(
            div()
                .max_w(px(f32::from(size::FILTER_FIELD)))
                .truncate()
                .child(row.label.clone()),
        )
        .children((!facts.is_empty()).then(|| words(theme, Token::InkMuted, facts.join(" · "))));

    if row.openable {
        clicked(base.clickable(theme), Click::Line(index), on_click).into_any_element()
    } else {
        base.into_any_element()
    }
}

fn links(
    view: &TopView,
    down: bool,
    theme: &Theme,
    on_click: &OnClick,
) -> Option<impl IntoElement> {
    let buttons = view.buttons.iter().enumerate().map(|(index, item)| {
        let on_click = Rc::clone(on_click);

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S4)))
            .children(
                item.color
                    .as_deref()
                    .map(|name| dot(theme, color_token(Some(name)))),
            )
            .child(
                Button::new(("top-button", index), item.text.clone(), theme)
                    .in_bar()
                    .disabled(down)
                    .on_click(move |_, window, cx| on_click(Click::Button(index), window, cx)),
            )
    });
    let lines = view
        .lines
        .iter()
        .enumerate()
        .map(|(index, row)| line(index, row, theme, on_click));

    (!view.lines.is_empty() || !view.buttons.is_empty()).then(|| {
        div()
            .id("top-links")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .h(px(f32::from(BAR)))
            .px(px(f32::from(space::S12)))
            .overflow_x_scroll()
            .children(lines)
            .child(div().flex_1())
            .children(buttons)
    })
}

fn filter_bar(
    view: &TopView,
    around: &Around<'_>,
    theme: &Theme,
    on_click: &OnClick,
) -> impl IntoElement {
    let selected = view
        .sorts
        .iter()
        .position(|sort| *sort == view.sort)
        .unwrap_or_default();
    let sorts = view.sorts.clone();
    let pick = Rc::clone(on_click);

    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(BAR)))
        .px(px(f32::from(space::S12)))
        .child(
            div().w(px(f32::from(size::FILTER_FIELD))).min_w_0().child(
                TextField::new(around.filter, "Filter tickets", theme)
                    .bare()
                    .icon(Lucide::Search),
            ),
        )
        .child(
            SegmentedControl::new(
                "top-sort",
                view.sorts.iter().map(|sort| sort_name(*sort)),
                selected,
                theme,
            )
            .in_bar()
            .on_select(move |index, window, cx| {
                if let Some(sort) = sorts.get(index) {
                    pick(Click::Sort(*sort), window, cx);
                }
            }),
        )
}

fn ticket(
    index: usize,
    row: &TicketView,
    selected: bool,
    theme: &Theme,
    on_click: &OnClick,
) -> impl IntoElement {
    let background = if selected {
        Token::Selected
    } else {
        Token::Deck
    };
    let priority = row
        .priority
        .map_or_else(String::new, |level| format!("p{level}"));
    let base = div()
        .id(("top-ticket", index))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(size::ROW)))
        .px(px(f32::from(space::S12)))
        .bg(paint(theme, background))
        .clickable_unless(selected, theme)
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::TABLE_NUMBER)))
                .child(chip(theme, ready_token(row.ready), ready_word(row.ready))),
        )
        .child(words(theme, Token::InkMuted, row.id.clone()))
        .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
        .child(
            words(theme, Token::InkMuted, format!("{} {priority}", row.epic))
                .typeset(text::CAPTION),
        );

    clicked(base, Click::Ticket(index), on_click)
}

fn notes(view: &TopView, note: Option<&str>, theme: &Theme) -> impl IntoElement {
    let rows = view
        .notes
        .iter()
        .map(String::as_str)
        .chain(note)
        .map(|text| words(theme, Token::StatusAttention, text).h(px(f32::from(NOTE))));

    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(px(f32::from(space::S12)))
        .typeset(text::CAPTION)
        .children(rows)
}

/// What the pane draws besides its own view.
#[derive(Clone, Copy)]
pub(crate) struct Around<'a> {
    pub(crate) steps: Option<&'a StepList>,
    /// Drawn on the CI step.
    pub(crate) ci: Option<CiMark>,
    pub(crate) note: Option<&'a str>,
    /// The filter field's text and focus.
    pub(crate) filter: &'a Entity<InputState>,
    /// The server is down, so no button can be pressed.
    pub(crate) down: bool,
    pub(crate) on_click: &'a OnClick,
}

/// `scroll` keeps the cursor's row in view.
pub(crate) fn top(
    view: &TopView,
    around: Around<'_>,
    scroll: &ScrollHandle,
    theme: &Theme,
) -> impl IntoElement {
    let Around {
        ci, down, on_click, ..
    } = around;
    let steps = around.steps.map(|steps| {
        div()
            .id("steps")
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(f32::from(size::STEP_LIST)))
            .overflow_y_scroll()
            .px(px(f32::from(space::S12)))
            .typeset(text::CAPTION)
            .child(words(
                theme,
                Token::InkMuted,
                format!("Steps {}", steps.count()),
            ))
            .child(step_rows(steps, ci, theme))
    });
    let rows: Vec<_> = view
        .tickets
        .iter()
        .enumerate()
        .map(|(index, row)| ticket(index, row, view.selected == Some(index), theme, on_click))
        .collect();
    let empty = rows.is_empty().then(|| {
        words(theme, Token::InkMuted, "No tickets")
            .h(px(f32::from(size::ROW)))
            .px(px(f32::from(space::S12)))
    });

    div()
        .flex()
        .flex_col()
        .size_full()
        .pb(px(f32::from(space::S6)))
        .children(links(view, down, theme, on_click))
        .children(steps)
        .child(filter_bar(view, &around, theme, on_click))
        .child(
            div()
                .id("tickets")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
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
    fn the_panel_takes_the_height_of_what_it_shows() {
        let extent = |links, tickets, notes| Extent {
            links,
            tickets,
            notes,
        };
        let table = [
            // No ticket still draws one row saying so.
            (extent(false, 0, 0), 0, 74),
            (extent(true, 3, 0), 0, 170),
            (extent(true, 3, 2), 0, 202),
            (extent(false, 1, 0), 2, 122),
            (extent(false, 1, 0), 50, 294),
        ];
        for (shown, steps, want) in table {
            assert_eq!(height(shown, steps), want, "{shown:?} {steps}");
        }
    }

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
