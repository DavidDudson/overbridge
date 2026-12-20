//! A pane's styled lines as GPUI elements. Only layout and colour are decided here; every colour is a [`Token`] of the theme.

use gpui::{IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::{Theme, Token};
use ob_gui_views::ViewLine;

const PAD: f32 = 10.0;
const GAP: f32 = 6.0;

/// The rows of `rows`, the one under the cursor on the selection colour.
pub(crate) fn lines(rows: &[ViewLine], theme: &Theme) -> impl IntoElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .size_full()
        .flex()
        .flex_col()
        .p(px(PAD))
        .overflow_hidden()
        .children(rows.iter().map(|row| {
            let background = if row.selected {
                Token::Selection
            } else {
                Token::Background
            };

            div()
                .flex()
                .gap(px(GAP))
                .whitespace_nowrap()
                .bg(paint(background))
                .children(row.spans.iter().map(|span| {
                    div()
                        .text_color(paint(span.token))
                        .child(span.text.trim_end().to_owned())
                }))
        }))
}
