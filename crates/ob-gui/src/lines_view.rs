//! A pane's styled lines as GPUI elements. Only layout and colour are decided here; every colour is a [`Token`] of the theme.

use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::{Theme, Token, metrics::size};
use ob_gui_views::{Mark, ViewLine};

use crate::lucide::Lucide;

const PAD: f32 = 10.0;
const GAP: f32 = 6.0;

/// The rows of `rows`, the one under the cursor on the selection colour.
pub(crate) fn lines(rows: &[ViewLine], theme: &Theme) -> impl IntoElement {
    column(rows, theme)
}

/// The rows of `rows` in a column that scrolls with `scroll`, so `scroll_to_item` brings a row into view.
pub(crate) fn scrolled(
    rows: &[ViewLine],
    theme: &Theme,
    scroll: &ScrollHandle,
) -> impl IntoElement + use<> {
    column(rows, theme)
        .id("scrolled-lines")
        .overflow_y_scroll()
        .track_scroll(scroll)
}

/// The rows of `rows` at their own height, for a parent that scrolls them with what is above.
pub(crate) fn listed(rows: &[ViewLine], theme: &Theme) -> Div {
    column(rows, theme).h_auto().flex_none()
}

fn column(rows: &[ViewLine], theme: &Theme) -> Div {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .size_full()
        .flex()
        .flex_col()
        .p(px(PAD))
        .overflow_hidden()
        .children(rows.iter().map(|row| {
            let background = if row.selected {
                Token::Selected
            } else {
                Token::Deck
            };

            div()
                .flex()
                .gap(px(GAP))
                .whitespace_nowrap()
                .bg(paint(background))
                .children(row.spans.iter().map(|span| {
                    let run = div().text_color(paint(span.token));

                    match span.mark {
                        Some(Mark::Silenced) => run
                            .flex()
                            .items_center()
                            .child(Icon::new(Lucide::BellOff).with_size(px(f32::from(size::ICON)))),
                        None => run.child(span.text.trim_end().to_owned()),
                    }
                }))
        }))
}
