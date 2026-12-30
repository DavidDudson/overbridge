//! The title bar's milestone log panel.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::Icon;
use ob_gui_api::control_ids::MILESTONE_OPEN;
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::milestones::Line;
use crate::needed::Spot;
use crate::overlays::surface;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    Close,
    Open(Spot),
}

pub(crate) type OnPress = Rc<dyn Fn(Press, &mut Window, &mut App)>;

fn row(index: usize, line: Line, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let press = Rc::clone(on_press);
    let target = line.target;

    div()
        .id(ElementId::from(("milestone-row", index)))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .clickable(theme)
        .on_press(MILESTONE_OPEN, move |_, window, cx| {
            press(Press::Open(target.clone()), window, cx);
        })
        .child(
            Icon::new(line.icon)
                .flex_none()
                .text_color(paint(theme, Some(Token::Ink))),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL_STRONG)
                .text_color(paint(theme, Some(Token::InkBright)))
                .child(line.what),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(theme, Some(Token::Ink)))
                .child(line.detail),
        )
        .child(
            div()
                .flex_none()
                .typeset(text::LABEL)
                .text_color(paint(theme, Some(Token::Ink)))
                .child(line.when),
        )
}

pub(crate) fn panel(lines: Vec<Line>, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let empty = lines.is_empty().then(|| {
        div()
            .px(px(f32::from(space::S12)))
            .typeset(text::LABEL)
            .text_color(paint(theme, Some(Token::Ink)))
            .child("No milestones yet")
    });

    surface(div(), theme, radius::POPUP)
        .id("milestones-panel")
        .occlude()
        .w(px(560.0))
        .max_h(px(420.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py(px(f32::from(space::S8)))
        .on_mouse_down_out(move |_, window, cx| close(Press::Close, window, cx))
        .children(
            lines
                .into_iter()
                .enumerate()
                .map(|(index, line)| row(index, line, theme, on_press)),
        )
        .children(empty)
}
