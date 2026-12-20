//! The command palette as GPUI elements: the query line over the commands that match it.

use gpui::{IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::{Palette, Theme, Token};

const WIDTH: f32 = 520.0;
const TOP: f32 = 60.0;
const ROWS: usize = 8;
/// The space around the palette's text, which the shell's own messages share.
pub(crate) const PAD: f32 = 8.0;

/// The palette, laid over the window.
pub(crate) fn view(palette: &Palette, theme: &Theme) -> impl IntoElement {
    let colour = |token: Token| rgb(theme.color(token).hex());
    let rows: Vec<_> = palette
        .matches()
        .take(ROWS)
        .enumerate()
        .map(|(index, command)| {
            let background = if index == palette.highlighted() {
                Token::Selection
            } else {
                Token::Panel
            };
            div()
                .px(px(PAD))
                .bg(colour(background))
                .child(command.title.clone())
        })
        .collect();
    div()
        .absolute()
        .top(px(TOP))
        .left(px(PAD))
        .w(px(WIDTH))
        .flex()
        .flex_col()
        .border_1()
        .border_color(colour(Token::Border))
        .bg(colour(Token::Panel))
        .child(
            div()
                .px(px(PAD))
                .text_color(colour(Token::Accent))
                .child(format!("> {}", palette.query())),
        )
        .children(rows)
}
