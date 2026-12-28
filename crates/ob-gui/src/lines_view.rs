//! Every colour is a theme [`Token`].

use std::cell::{Cell, RefCell};
use std::ops::Range;

use gpui::{
    AnyElement, Div, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText,
    div, px, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::{Theme, Token, metrics::size};
use ob_gui_views::{Mark, ViewLine, compat_notice};
use ob_proto::gui::Compat;

use crate::lucide::Lucide;
use crate::{check_icon, fonts};

const GAP: f32 = 6.0;

thread_local! {
    /// The failures this frame met, for the error log.
    static FAULTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SERVER_OLDER: Cell<bool> = const { Cell::new(false) };
}

/// Returns whether it changed.
pub(crate) fn set_server_older(older: bool) -> bool {
    SERVER_OLDER.replace(older) != older
}

/// What to say while the server is an older build than this window.
pub(crate) fn older_notice() -> Option<&'static str> {
    SERVER_OLDER
        .get()
        .then(|| compat_notice(Compat::ServerOlder))
        .flatten()
}

pub(crate) fn fault(message: &str) {
    FAULTS.with_borrow_mut(|faults| faults.push(message.to_owned()));
}

pub(crate) fn take_faults() -> Vec<String> {
    FAULTS.take()
}

/// Keeps a failure off the pane. Its row stays, empty, so row numbers hold.
pub(crate) fn kept_off(row: &ViewLine) -> bool {
    row.failure().map(fault).is_some()
}

/// A pane with only failures to show still says something.
fn unavailable(rows: &[ViewLine], theme: &Theme) -> Option<Div> {
    (!rows.is_empty() && rows.iter().all(|row| row.failure().is_some())).then(|| {
        div()
            .text_color(rgb(theme.color(Token::InkMuted).hex()))
            .child(older_notice().unwrap_or("Unavailable"))
    })
}

pub(crate) fn lines(rows: &[ViewLine], theme: &Theme) -> impl IntoElement {
    column(rows, theme, false)
}

/// `scroll_to_item` on `scroll` brings a row into view.
pub(crate) fn scrolled(
    rows: &[ViewLine],
    theme: &Theme,
    scroll: &ScrollHandle,
) -> impl IntoElement + use<> {
    column(rows, theme, false)
        .id("scrolled-lines")
        .overflow_y_scroll()
        .track_scroll(scroll)
}

pub(crate) fn grid(
    rows: &[ViewLine],
    theme: &Theme,
    each: &dyn Fn(usize, Div) -> AnyElement,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .p(px(f32::from(size::DRAWER_PAD)))
        .overflow_hidden()
        .font_family(fonts::MONO)
        .children(rows.iter().enumerate().map(|(index, row)| {
            if kept_off(row) {
                return div().into_any_element();
            }
            each(index, grid_line(row, theme))
        }))
        .children(unavailable(rows, theme))
}

/// One row of a [`grid`], all the same height.
pub(crate) fn grid_line(row: &ViewLine, theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let background = if row.selected {
        Token::Selected
    } else {
        Token::Deck
    };

    div()
        .flex()
        .flex_none()
        .w_full()
        .h(px(f32::from(size::TOOL_ROW)))
        .items_center()
        .whitespace_nowrap()
        .bg(paint(background))
        .children(row.spans.iter().map(|span| {
            div()
                .flex_none()
                .text_color(paint(span.token))
                .child(span.text.clone())
        }))
}

/// Wrapped rows that stay put above or below a list that scrolls.
pub(crate) fn wrapped_block(rows: &[ViewLine], theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(px(f32::from(size::DRAWER_PAD)))
        .children(rows.iter().map(|row| wrapped_row(row, theme)))
        .children(unavailable(rows, theme))
}

pub(crate) fn wrapped_row(row: &ViewLine, theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());
    if kept_off(row) {
        return div();
    }
    let background = if row.selected {
        Token::Selected
    } else {
        Token::Deck
    };
    let last = row.spans.len().saturating_sub(1);
    let line = div().flex().flex_none().min_h(px(f32::from(size::ICON)));
    if exact(row) {
        let filled = |mark: Mark| row.spans.iter().any(|span| span.mark == Some(mark));
        let ground = match (filled(Mark::Added), filled(Mark::Removed)) {
            (true, _) => Token::DiffAdded,
            (false, true) => Token::DiffRemoved,
            (false, false) => background,
        };
        // a filled line under the cursor still shows the cursor
        let ground = if row.selected {
            Token::Selected
        } else {
            ground
        };

        return line
            .bg(paint(ground))
            .child(div().flex_1().min_w_0().child(marked(row, theme)));
    }

    line.gap(px(GAP))
        .bg(paint(background))
        .children(row.spans.iter().enumerate().map(|(index, span)| {
            let run = div()
                .text_color(paint(span.token))
                .child(span.text.trim_end().to_owned());
            if index == last {
                run.flex_1().min_w_0()
            } else {
                run.flex_none()
            }
        }))
}

/// Spans that are pieces of one line of text, which a gap between them or a trim would break.
fn exact(row: &ViewLine) -> bool {
    row.spans.iter().any(|span| {
        !matches!(span.mark, None | Some(Mark::Silenced))
            || matches!(
                span.token,
                Token::SyntaxKeyword
                    | Token::SyntaxString
                    | Token::SyntaxNumber
                    | Token::SyntaxComment
                    | Token::SyntaxFunction
                    | Token::SyntaxType
                    | Token::SyntaxConstant
                    | Token::SyntaxAttribute
            )
    })
}

fn marked(row: &ViewLine, theme: &Theme) -> StyledText {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let mut text = String::new();
    let highlights: Vec<(Range<usize>, HighlightStyle)> = row
        .spans
        .iter()
        .map(|span| {
            let start = text.len();
            text.push_str(&span.text);
            let style = HighlightStyle {
                color: Some(paint(span.token).into()),
                background_color: (span.mark == Some(Mark::AddedWord))
                    .then(|| paint(Token::DiffChanged).into()),
                strikethrough: (span.mark == Some(Mark::RemovedWord)).then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                }),
                ..HighlightStyle::default()
            };
            (start..text.len(), style)
        })
        .collect();

    StyledText::new(text).with_highlights(highlights)
}

pub(crate) fn flowed(rows: &[ViewLine], theme: &Theme) -> Div {
    div()
        .w_full()
        .flex_none()
        .flex()
        .flex_col()
        .font_family(fonts::MONO)
        .children(
            rows.iter()
                .filter(|row| !kept_off(row))
                .map(|row| div().w_full().min_w_0().child(marked(row, theme))),
        )
        .children(unavailable(rows, theme))
}

/// For a parent that scrolls them with what is above.
pub(crate) fn listed(rows: &[ViewLine], theme: &Theme) -> Div {
    column(rows, theme, false).h_auto().flex_none()
}

pub(crate) fn listed_wrapping(rows: &[ViewLine], theme: &Theme) -> Div {
    column(rows, theme, true).h_auto().flex_none()
}

fn column(rows: &[ViewLine], theme: &Theme, wrap: bool) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .size_full()
        .flex()
        .flex_col()
        .p(px(f32::from(size::DRAWER_PAD)))
        .overflow_hidden()
        .children(rows.iter().enumerate().map(|(index, row)| {
            if kept_off(row) {
                return div();
            }
            let background = if row.selected {
                Token::Selected
            } else {
                Token::Deck
            };

            let line = div().flex().gap(px(GAP)).bg(paint(background));
            let line = if wrap { line } else { line.whitespace_nowrap() };

            line.children(row.spans.iter().map(|span| {
                let run = div().text_color(paint(span.token));
                let run = if wrap { run.min_w_0() } else { run };

                match span.mark {
                    Some(Mark::Silenced) => run
                        .flex()
                        .items_center()
                        .child(Icon::new(Lucide::BellOff).with_size(px(f32::from(size::ICON)))),
                    Some(Mark::Check(icon)) => run.flex().flex_none().items_center().child(
                        div().id(("line-check", index)).child(check_icon::hovered(
                            icon,
                            size::CHECK_ICON,
                            span.token,
                            theme,
                        )),
                    ),
                    Some(
                        Mark::Added
                        | Mark::Removed
                        | Mark::AddedWord
                        | Mark::RemovedWord
                        | Mark::Fault,
                    )
                    | None => run.child(span.text.trim_end().to_owned()),
                }
            }))
        }))
        .children(unavailable(rows, theme))
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Token;
    use ob_gui_views::{Span, ViewLine};
    use pretty_assertions::assert_eq;

    use super::exact;

    #[test]
    fn a_syntax_coloured_row_is_drawn_as_one_text_and_a_column_row_is_not() {
        let row = |token| ViewLine {
            spans: vec![Span::new("pub ", token), Span::new("fn", Token::Ink)],
            selected: false,
        };

        assert_eq!(
            (
                exact(&row(Token::SyntaxKeyword)),
                exact(&row(Token::InkMuted))
            ),
            (true, false)
        );
    }
}
