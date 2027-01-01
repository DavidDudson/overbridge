//! Drawn from [`Theme`] tokens and shown in the gallery.

pub(crate) mod bound_input;
pub(crate) mod button;
pub(crate) mod checkbox;
pub(crate) mod clickable;
pub(crate) mod icon_button;
pub(crate) mod list_field;
pub(crate) mod number_field;
pub(crate) mod radio_group;
pub(crate) mod segmented_control;
pub(crate) mod select;
pub(crate) mod switch;
pub(crate) mod text_field;
pub(crate) mod view_header;

use gpui::{
    App, Div, ElementId, FocusHandle, Hsla, ParentElement as _, Styled as _, Window, div, px, rgb,
    transparent_black,
};
use ob_gui_api::metrics::{radius, space};
use ob_gui_api::{Theme, Token};

/// No token paints nothing.
pub(crate) fn paint(theme: &Theme, token: Option<Token>) -> Hsla {
    token.map_or_else(transparent_black, |token| {
        rgb(theme.color(token).hex()).into()
    })
}

/// On a primary fill `Focus` can equal the fill, so the label's colour takes its place.
pub(crate) const fn ring_token(fill: Option<Token>) -> Token {
    match fill {
        Some(Token::Primary) => Token::PrimaryInk,
        _ => Token::Focus,
    }
}

/// The 2px focus ring is drawn inside the edge so a scrolling parent cannot clip it.
pub(crate) fn ringed(control: impl gpui::IntoElement, ring: Option<Hsla>) -> Div {
    // A column parent stretches its children; the frame inside this row keeps the control's width, and the ring's.
    div()
        .flex()
        .flex_none()
        .child(framed(div().relative().flex().flex_none(), control, ring))
}

/// For a field or a button that fills, which takes its parent's width.
pub(crate) fn ringed_field(control: impl gpui::IntoElement, ring: Option<Hsla>) -> Div {
    framed(div().relative().w_full(), control, ring)
}

fn framed(frame: Div, control: impl gpui::IntoElement, ring: Option<Hsla>) -> Div {
    let frame = frame.child(control);
    match ring {
        Some(colour) => frame.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(px(f32::from(radius::CONTROL)))
                .border(px(f32::from(space::S2)))
                .border_color(colour),
        ),
        None => frame,
    }
}

/// For a library widget that keeps its focus handle to itself: the wrapper tracks the returned handle. The flag says whether
/// the keyboard has focus inside.
pub(crate) fn focus_within(
    id: ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (FocusHandle, bool) {
    let handle = window
        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let focused = handle.contains_focused(window, cx) && window.last_input_was_keyboard();
    (handle, focused)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_ring_keeps_off_the_colour_of_a_primary_fill() {
        let cases = [
            (Some(Token::Primary), Token::PrimaryInk),
            (Some(Token::Deck), Token::Focus),
            (Some(Token::Selected), Token::Focus),
            (None, Token::Focus),
        ];

        for (fill, ring) in cases {
            assert_eq!(ring_token(fill), ring, "{fill:?}");
        }
    }
}
