//! Draws the Key changes panel; what it says is decided in `key_changes`.

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::KEY_CHANGES_ROW;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_diff::CodeRef;

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::key_changes::{Panel, Row};

pub(crate) fn view(
    panel: Panel,
    theme: &Theme,
    on_pick: impl Fn(&CodeRef, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let line = || {
        div()
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S4)))
    };
    let row = |(at, one): (usize, Row)| {
        let (pick, code) = (on_pick.clone(), one.code);

        line()
            .id(("key-change", at))
            .debug_selector(move || format!("key-change-{at}"))
            .clickable(theme)
            .on_press(KEY_CHANGES_ROW, move |_, window, cx| {
                pick(&code, window, cx);
            })
            .child(
                div()
                    .text_color(paint(theme, Some(Token::InkBright)))
                    .child(one.place.replace(char::is_control, " ")),
            )
            .child(div().text_color(muted).child(one.why))
            .into_any_element()
    };
    let content: Vec<AnyElement> = match panel {
        Panel::Said(words) => vec![line().text_color(muted).child(words).into_any_element()],
        Panel::Listed(rows) => rows.into_iter().enumerate().map(row).collect(),
    };

    div()
        .id("key-changes-panel")
        .debug_selector(|| "key-changes-panel".to_owned())
        .size_full()
        .overflow_y_scroll()
        .py(px(f32::from(space::S4)))
        .typeset(text::CAPTION)
        .children(content)
        .into_any_element()
}
