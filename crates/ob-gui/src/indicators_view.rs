//! Draws the indicators and their popover; what they say is decided in `indicators`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::click_log;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::count_badge::count_badge;
use crate::fonts::Typeset as _;
use crate::indicators::{Body, Indicator, Kind, Line};
use crate::overlays::surface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Press(Kind),
    OverButton(Kind, bool),
    OverPanel(bool),
    PressedOutside,
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// The icon, its state's shape and its count.
pub(crate) fn mark(one: Indicator, theme: &Theme) -> impl IntoElement {
    let ink = paint(theme, Some(one.mark.ink()));
    let icon = |name: crate::lucide::Lucide, side: u16| {
        Icon::new(name)
            .with_size(px(f32::from(side)))
            .text_color(ink)
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .text_color(ink)
        .child(icon(one.kind.icon(), size::ICON))
        .children(
            one.mark
                .shape()
                .map(|shape| icon(shape, size::PRIORITY_ICON)),
        )
        .children(
            (one.count > 0).then(|| count_badge(usize::try_from(one.count).unwrap_or(usize::MAX))),
        )
}

/// Each button is as tall as `row`, so the popover under the row touches it.
pub(crate) fn buttons(all: [Indicator; 4], row: u16, theme: &Theme, on_act: &OnAct) -> Div {
    div().flex().flex_none().children(all.map(|one| {
        let kind = one.kind;
        let press = Rc::clone(on_act);
        let hover = Rc::clone(on_act);

        div()
            .id(kind.title())
            .flex()
            .flex_none()
            .items_center()
            .h(px(f32::from(row)))
            .px(px(f32::from(space::S4)))
            .clickable(theme)
            .on_hover(move |over, window, cx| hover(Act::OverButton(kind, *over), window, cx))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                click_log::record(kind.control(), window, cx);
                press(Act::Press(kind), window, cx);
            })
            .child(mark(one, theme))
    }))
}

fn line(one: &Line, theme: &Theme) -> impl IntoElement {
    let muted = paint(theme, Some(Token::InkMuted));

    div()
        .flex()
        .gap(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::PRIORITY_ICON)))
                .children(one.mark.shape().map(|shape| {
                    Icon::new(shape)
                        .with_size(px(f32::from(size::PRIORITY_ICON)))
                        .text_color(paint(theme, Some(one.mark.ink())))
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_color(paint(theme, Some(one.mark.ink())))
                        .child(one.title.clone()),
                )
                .children(
                    one.note
                        .clone()
                        .map(|note| div().text_color(muted).child(note)),
                ),
        )
}

pub(crate) fn popover(kind: Kind, body: &Body, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let said = |words: String| div().text_color(muted).child(words);
    let content = match body {
        Body::Loading => vec![said("Loading".to_owned()).into_any_element()],
        Body::Empty(words) => vec![said((*words).to_owned()).into_any_element()],
        Body::Listed(runs) => runs
            .iter()
            .flat_map(|(head, lines)| {
                std::iter::once(
                    div()
                        .pt(px(f32::from(space::S6)))
                        .text_color(muted)
                        .child(*head)
                        .into_any_element(),
                )
                .chain(lines.iter().map(|one| line(one, theme).into_any_element()))
            })
            .collect(),
    };
    let hover = Rc::clone(on_act);
    let outside = Rc::clone(on_act);

    surface(div(), theme, radius::POPUP)
        .id("indicator-popover")
        .occlude()
        .w(px(f32::from(size::INDICATOR_POPOVER)))
        .max_h(px(f32::from(size::INDICATOR_POPOVER_HEIGHT)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .p(px(f32::from(space::S12)))
        .typeset(text::CAPTION)
        .on_hover(move |over, window, cx| hover(Act::OverPanel(*over), window, cx))
        .on_mouse_down_out(move |_, window, cx| outside(Act::PressedOutside, window, cx))
        .child(
            div()
                .typeset(text::HEADING)
                .text_color(paint(theme, Some(Token::InkBright)))
                .child(kind.title()),
        )
        .children(content)
        .into_any_element()
}
