//! Draws the header's running checks and their table; `local_checks` decides what they say.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use jiff::tz::TimeZone;
use ob_gui_api::control_ids::CHECKS_LOCAL;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::check_icon;
use crate::click_log;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::local_checks::{ACTIVE_HEADS, RECENT_HEADS, Row, Strip, Table};
use crate::overlays::surface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Press,
    OverButton(bool),
    OverPanel(bool),
    PressedOutside,
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// As tall as `row`, so the popover under the row touches it. It opens that popover only while
/// there are local checks to list.
pub(crate) fn strip(strip: &Strip, row: u16, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let muted = paint(theme, Some(Token::InkMuted));
    let body = div()
        .id("local-checks")
        .flex()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .h(px(f32::from(row)))
        .px(px(f32::from(space::S4)))
        // First, so a header too narrow for the strip never cuts it.
        .child(
            div()
                .flex_none()
                .child(strip.eta.words(&TimeZone::system())),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .children(strip.running.iter().map(|chip| {
            div()
                .flex()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(f32::from(space::S4)))
                .child(check_icon::drawn(
                    chip.icon,
                    size::CHECK_ICON,
                    Token::StatusRunning,
                    theme,
                ))
                .child(
                    div()
                        .min_w(px(f32::from(size::CHECKS_NAME_MIN)))
                        .max_w(px(f32::from(size::CHECKS_NAME)))
                        .truncate()
                        .child(chip.name.clone()),
                )
        })),
        )
        .children((strip.more > 0).then(|| div().flex_none().child(format!("+{}", strip.more))))
        .children((strip.queued > 0).then(|| {
            div()
                .flex_none()
                .text_color(muted)
                .child(format!("{} queued", strip.queued))
        }));

    if !strip.local {
        return body.into_any_element();
    }
    let press = Rc::clone(on_act);
    let hover = Rc::clone(on_act);

    body.clickable(theme)
        .on_hover(move |over, window, cx| hover(Act::OverButton(*over), window, cx))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            click_log::record(CHECKS_LOCAL, window, cx);
            press(Act::Press, window, cx);
        })
        .into_any_element()
}

fn cell(words: impl Into<String>) -> Div {
    div()
        .flex_none()
        .w(px(f32::from(size::CHECKS_CELL)))
        .truncate()
        .child(words.into())
}

fn line(first: AnyElement, command: impl Into<String>, cells: [Div; 4]) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::CHECK_ICON)))
                .child(first),
        )
        .child(div().flex_1().min_w_0().truncate().child(command.into()))
        .children(cells)
}

fn section(title: &'static str, heads: [&'static str; 4], rows: &[Row], theme: &Theme) -> Div {
    let muted = paint(theme, Some(Token::InkMuted));
    let head = line(div().into_any_element(), title, heads.map(cell)).text_color(muted);

    div()
        .flex()
        .flex_col()
        .child(head)
        .children(rows.iter().map(|row| {
            let [first, rest @ ..] = row.cells.each_ref();
            let [second, third, fourth] = rest;
            let first = cell(first.clone()).text_color(paint(theme, Some(row.token)));

            line(
                check_icon::drawn(row.icon, size::CHECK_ICON, row.token, theme).into_any_element(),
                row.command.clone(),
                [
                    first,
                    cell(second.clone()),
                    cell(third.clone()),
                    cell(fourth.clone()),
                ],
            )
        }))
}

pub(crate) fn popover(table: &Table, theme: &Theme, on_act: &OnAct) -> AnyElement {
    let hover = Rc::clone(on_act);
    let outside = Rc::clone(on_act);

    surface(div(), theme, radius::POPUP)
        .id("local-checks-popover")
        .occlude()
        .w(px(f32::from(size::CHECKS_POPOVER)))
        .max_h(px(f32::from(size::INDICATOR_POPOVER_HEIGHT)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S12)))
        .typeset(text::CAPTION)
        .on_hover(move |over, window, cx| hover(Act::OverPanel(*over), window, cx))
        .on_mouse_down_out(move |_, window, cx| outside(Act::PressedOutside, window, cx))
        .child(section("Checks", ACTIVE_HEADS, &table.active, theme))
        .children(
            (!table.recent.is_empty())
                .then(|| section("Latest runs", RECENT_HEADS, &table.recent, theme)),
        )
        .into_any_element()
}
