//! The floating things screens are composed from. Each is one module, drawn from [`Theme`] tokens and shown in the gallery.

pub(crate) mod command_palette;
pub(crate) mod context_menu;
pub(crate) mod dialog;
pub(crate) mod hover_card;
pub(crate) mod key_hint;
pub(crate) mod notification;
pub(crate) mod shortcuts;
pub(crate) mod tooltip;

use gpui::{BoxShadow, Hsla, Styled, px, rgb};
use ob_gui_api::{Theme, Token};

use crate::controls::paint;

/// The theme's shadow as GPUI draws it: its blur is the deviation, half of what CSS calls the radius.
pub(crate) fn shadow(theme: &Theme) -> Vec<BoxShadow> {
    let shadow = theme.shadow();
    let mut color: Hsla = rgb(shadow.color.hex()).into();
    color.a = f32::from(shadow.alpha) / f32::from(u8::MAX);
    vec![
        BoxShadow::new(px(0.), px(f32::from(shadow.offset_y)), color)
            .blur_radius(px(f32::from(shadow.blur) / 2.))
            .spread_radius(px(f32::from(shadow.spread))),
    ]
}

/// `element` as a floating surface: its ground, edge, corner and shadow.
pub(crate) fn surface<E: Styled>(element: E, theme: &Theme, radius: u16) -> E {
    element
        .bg(paint(theme, Some(Token::Deck)))
        .border_1()
        .border_color(paint(theme, Some(Token::Edge)))
        .rounded(px(f32::from(radius)))
        .shadow(shadow(theme))
}
