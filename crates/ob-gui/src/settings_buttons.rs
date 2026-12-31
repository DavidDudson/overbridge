//! The Top buttons table: a preview of a workspace's header, then each button with its switch and moves.

use std::rc::Rc;

use gpui::{
    AnyElement, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};
use ob_gui_api::control_ids::{
    SETTINGS_BUTTON_LEFT, SETTINGS_BUTTON_RIGHT, SETTINGS_BUTTON_TOGGLE,
};
use ob_gui_api::metrics::{TextStyle, radius, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{ButtonItem, ButtonSide, SettingsPane};

use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::controls::switch::Switch;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::settings_view::{Act, OnAct};

fn gap(steps: u16) -> gpui::Pixels {
    px(f32::from(steps))
}

fn ink(theme: &Theme, style: TextStyle, token: Token) -> Div {
    div().typeset(style).text_color(paint(theme, Some(token)))
}

/// The buttons the header draws, in the order it draws them.
fn preview(items: &[ButtonItem], theme: &Theme) -> Div {
    let side = |side: ButtonSide| {
        items
            .iter()
            .filter(move |item| item.on && item.header && item.side == side)
            .map(|item| {
                ink(theme, text::LABEL, Token::InkBright)
                    .px(gap(space::S8))
                    .py(gap(space::S4))
                    .border_1()
                    .border_color(paint(theme, Some(Token::Line)))
                    .rounded(gap(radius::CONTROL))
                    .child(SharedString::from(item.label.clone()))
            })
    };

    div()
        .flex()
        .flex_col()
        .gap(gap(space::S4))
        .child(
            ink(theme, text::CAPTION, Token::InkMuted)
                .child("How the top of a workspace will look"),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(gap(space::S8))
                .children(side(ButtonSide::Left))
                .child(ink(theme, text::CAPTION, Token::InkMuted).child("· lineage ·"))
                .children(side(ButtonSide::Right)),
        )
}

fn row(item: &ButtonItem, locked: bool, theme: &Theme, on_act: &OnAct) -> Div {
    let toggle = {
        let (on_act, id) = (Rc::clone(on_act), item.id.clone());

        Switch::new(
            SharedString::from(format!("settings-button-{}", item.id)),
            SharedString::from(item.label.clone()),
            item.on,
            theme,
        )
        .disabled(locked)
        .on_press(SETTINGS_BUTTON_TOGGLE, move |_, window, cx| {
            on_act(Act::ToggleButton(id.clone()), window, cx);
        })
    };
    let arrow = |left: bool| {
        let (on_act, id) = (Rc::clone(on_act), item.id.clone());
        let (icon, word, control, can) = if left {
            (
                Lucide::ArrowLeft,
                "left",
                SETTINGS_BUTTON_LEFT,
                item.moves.left,
            )
        } else {
            (
                Lucide::ArrowRight,
                "right",
                SETTINGS_BUTTON_RIGHT,
                item.moves.right,
            )
        };

        IconButton::new(
            SharedString::from(format!("settings-button-{word}-{}", item.id)),
            icon,
            SharedString::from(format!("Move {} {word}", item.label)),
            theme,
        )
        .disabled(locked || !can)
        .on_press(control, move |_, window, cx| {
            on_act(Act::MoveButton(id.clone(), left), window, cx);
        })
    };

    div()
        .flex()
        .items_center()
        .gap(gap(space::S12))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(gap(space::S4))
                .child(div().flex().child(toggle))
                .child(ink(theme, text::CAPTION, Token::InkMuted).child(item.detail)),
        )
        .child(arrow(true))
        .child(arrow(false))
}

pub(crate) fn table(
    pane: &SettingsPane,
    locked: bool,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let items = pane.button_items();
    let none = items
        .is_empty()
        .then(|| ink(theme, text::LABEL, Token::InkMuted).child("config.yml lists no buttons."));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(gap(space::S12))
        .child(preview(&items, theme))
        .children(items.iter().map(|item| row(item, locked, theme, on_act)))
        .children(none)
        .into_any_element()
}
