use gpui::{App, ClickEvent, IntoElement, ParentElement as _, Styled as _, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{SERVER_LOG, SERVER_RECONNECT};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};

use crate::controls::button::{Button, Variant};
use crate::lucide::Lucide;

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub(crate) struct Banner {
    pub(crate) explanation: String,
    pub(crate) tries: String,
    pub(crate) open_log: Click,
    pub(crate) reconnect: Click,
}

pub(crate) fn banner(facts: Banner, theme: &Theme) -> impl IntoElement + use<> {
    let paint = |token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_b_1()
        .border_color(paint(Token::StatusFailed))
        .child(
            Icon::new(Lucide::TriangleAlert)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(Token::StatusFailed)),
        )
        .child(
            div()
                .flex_1()
                .child(format!("Server disconnected. {}", facts.explanation)),
        )
        .child(facts.tries)
        .child(
            Button::new("server-log", "Open server log", theme)
                .on_press(SERVER_LOG, facts.open_log),
        )
        .child(
            Button::new("server-reconnect", "Reconnect now", theme)
                .variant(Variant::Primary)
                .on_press(SERVER_RECONNECT, facts.reconnect),
        )
}
