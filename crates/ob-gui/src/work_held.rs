//! Draws Work's Held view: a row per frozen or iceboxed workspace, each with Thaw.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::WORK_HELD_THAW;
use ob_gui_api::metrics::space;
use ob_gui_api::{Theme, Token};
use ob_gui_views::{HeldWorkspaceList, HeldWorkspaceRow};

use crate::controls::button::{Button, Variant};
use crate::lines_view;

type OnThaw = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn row(at: usize, found: &HeldWorkspaceRow, theme: &Theme, thaw: &OnThaw) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let background = if found.selected {
        Token::Selected
    } else {
        Token::Deck
    };
    let since = if found.age.is_empty() {
        found.why.clone()
    } else {
        format!("{} · {}", found.why, found.age)
    };
    let thaw = Rc::clone(thaw);
    let ws = found.ws.clone();

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .px(px(f32::from(space::S6)))
        .py(px(f32::from(space::S6)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .bg(paint(background))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .gap(px(f32::from(space::S6)))
                        .child(
                            div()
                                .text_color(paint(Token::InkBright))
                                .child(found.title.clone().unwrap_or_else(|| found.ws.clone())),
                        )
                        .children(found.title.is_some().then(|| {
                            div()
                                .text_color(paint(Token::InkMuted))
                                .child(found.ws.clone())
                        }))
                        .child(div().text_color(paint(Token::InkMuted)).child(since)),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(paint(Token::InkMuted))
                        .child(found.detail.clone()),
                ),
        )
        .child(
            Button::new(("work-held-thaw", at), "Thaw", theme)
                .variant(Variant::Primary)
                .on_press(WORK_HELD_THAW, move |_, window, cx| thaw(&ws, window, cx)),
        )
        .into_any_element()
}

pub(crate) fn work_held(
    list: &HeldWorkspaceList,
    theme: &Theme,
    scroll: &ScrollHandle,
    thaw: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let thaw: OnThaw = Rc::new(thaw);
    let empty = list.rows.is_empty().then(|| {
        div()
            .p(px(f32::from(space::S6)))
            .text_color(rgb(theme.color(Token::Ink).hex()))
            .child(list.empty)
    });

    div()
        .flex()
        .flex_col()
        .size_full()
        .children((!list.above.is_empty()).then(|| lines_view::listed(&list.above, theme)))
        .children(empty)
        .child(
            div()
                .id("work-held")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .children(
                    list.rows
                        .iter()
                        .enumerate()
                        .map(|(at, found)| row(at, found, theme, &thaw)),
                ),
        )
        .into_any_element()
}
