//! Above the pane of a held workspace: why, what it waits on, and the way out.

use gpui::{App, ClickEvent, IntoElement, ParentElement as _, Styled as _, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{HOLD_LINK, HOLD_THAW};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{HoldFace, HoldWait, Theme, Token};

use crate::controls::button::{Button, Variant};
use crate::hold::{icon, since};

pub(crate) type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A wait with no click has nowhere to go.
pub(crate) fn banner(
    facts: &HoldFace,
    now: u64,
    link: &dyn Fn(&HoldWait) -> Option<Click>,
    thaw: Option<Click>,
    theme: &Theme,
) -> impl IntoElement + use<> {
    let paint = |token| rgb(theme.color(token).hex());
    let (mark, mark_ink) = icon(facts.kind);
    let thaws = facts.since.map_or_else(
        || facts.thaws.to_owned(),
        |at| format!("Since {}. {}", since(at, now), facts.thaws),
    );
    let waits = facts.waits.iter().enumerate().map(|(at, one)| {
        link(one).map_or_else(
            || div().child(one.text.clone()).into_any_element(),
            |click| {
                Button::new(("hold-wait", at), one.text.clone(), theme)
                    .on_press(HOLD_LINK, click)
                    .into_any_element()
            },
        )
    });

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .child(
            Icon::new(mark)
                .with_size(px(f32::from(size::ICON)))
                .text_color(paint(mark_ink)),
        )
        .child(facts.why)
        .children(waits)
        .child(
            div()
                .flex_1()
                .text_color(paint(Token::InkMuted))
                .child(thaws),
        )
        .children(thaw.map(|click| {
            Button::new("hold-thaw", "Thaw", theme)
                .variant(Variant::Primary)
                .on_press(HOLD_THAW, click)
        }))
}
