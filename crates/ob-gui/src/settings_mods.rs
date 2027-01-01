//! The Mods list: each mod a workspace can load, with its switch and the agents still waiting for the choice.

use std::rc::Rc;

use gpui::{
    AnyElement, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};
use ob_gui_api::control_ids::SETTINGS_MOD_TOGGLE;
use ob_gui_api::metrics::{TextStyle, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_views::{ModItem, SettingsPane};

use crate::controls::paint;
use crate::controls::switch::Switch;
use crate::fonts::Typeset as _;
use crate::settings_view::{Act, OnAct};

fn gap(steps: u16) -> gpui::Pixels {
    px(f32::from(steps))
}

fn ink(theme: &Theme, style: TextStyle, token: Token) -> Div {
    div().typeset(style).text_color(paint(theme, Some(token)))
}

fn row(item: &ModItem, locked: bool, theme: &Theme, on_act: &OnAct) -> Div {
    let (on_act, name) = (Rc::clone(on_act), item.name.clone());
    let toggle = Switch::new(
        SharedString::from(format!("settings-mod-{}", item.name)),
        SharedString::from(item.name.clone()),
        item.on,
        theme,
    )
    .disabled(locked)
    .on_press(SETTINGS_MOD_TOGGLE, move |_, window, cx| {
        on_act(Act::ToggleMod(name.clone()), window, cx);
    });
    let from = if item.bundled {
        "Bundled with Overbridge"
    } else {
        "Installed in your mods folder"
    };
    let pending = (!item.pending.is_empty()).then(|| {
        ink(theme, text::CAPTION, Token::StatusAttention).child(SharedString::from(format!(
            "Pending in {}: applies at the next start or resume",
            item.pending.join(", ")
        )))
    });

    div()
        .flex()
        .flex_col()
        .gap(gap(space::S4))
        .child(div().flex().child(toggle))
        .child(ink(theme, text::CAPTION, Token::InkMuted).child(from))
        .children(pending)
}

pub(crate) fn table(
    pane: &SettingsPane,
    locked: bool,
    theme: &Theme,
    on_act: &OnAct,
) -> AnyElement {
    let items = pane.mod_items();
    let none = items.is_empty().then(|| {
        ink(theme, text::LABEL, Token::InkMuted)
            .child("No mods found. Install one with overbridge mods install <source>.")
    });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(gap(space::S12))
        .children(items.iter().map(|item| row(item, locked, theme, on_act)))
        .children(none)
        .into_any_element()
}
