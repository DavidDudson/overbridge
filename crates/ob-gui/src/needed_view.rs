//! The top-bar "needs you" button's panel.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::Icon;
use ob_gui_api::control_ids::NEEDED_OPEN;
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::needed::{Needed, Section};
use crate::overlays::surface;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    Close,
    Open(Needed),
}

pub(crate) type OnPress = Rc<dyn Fn(Press, &mut Window, &mut App)>;

fn row(index: usize, item: &Needed, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let press = Rc::clone(on_press);
    let chosen = item.clone();

    div()
        .id(ElementId::from(("needed-row", index)))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .clickable(theme)
        .on_press(NEEDED_OPEN, move |_, window, cx| {
            press(Press::Open(chosen.clone()), window, cx);
        })
        .child(
            Icon::new(item.icon)
                .flex_none()
                .text_color(paint(theme, Some(Token::Ink))),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL_STRONG)
                .text_color(paint(theme, Some(Token::InkBright)))
                .child(item.title.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(theme, Some(Token::Ink)))
                .child(item.detail.clone()),
        )
}

fn heading(label: String, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .typeset(text::LABEL)
        .text_color(paint(theme, Some(Token::Ink)))
        .child(label)
}

pub(crate) fn panel(items: &[Needed], theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let sections = Section::ALL.into_iter().flat_map(|section| {
        let rows: Vec<(usize, &Needed)> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.section == section)
            .collect();
        let head = (!rows.is_empty()).then(|| {
            heading(format!("{} {}", section.title(), rows.len()), theme).into_any_element()
        });

        head.into_iter().chain(
            rows.into_iter()
                .map(|(index, item)| row(index, item, theme, on_press).into_any_element()),
        )
    });
    let empty = items
        .is_empty()
        .then(|| heading("Nothing needs you".to_owned(), theme));

    surface(div(), theme, radius::POPUP)
        .id("needed-panel")
        .occlude()
        .w(px(480.0))
        .max_h(px(420.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py(px(f32::from(space::S8)))
        .on_mouse_down_out(move |_, window, cx| close(Press::Close, window, cx))
        .children(sections)
        .children(empty)
}
