use std::rc::Rc;

use gpui::{
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use ob_gui_api::control_ids::{APPS_LOG, APPS_OPEN};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use crate::apps_menu::{Menu, Row};
use crate::controls::button::Button;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::overlays::surface;
use crate::pr_header_view::{OnPress, Press};

fn muted(value: impl Into<String>, theme: &Theme) -> impl IntoElement {
    div()
        .px(px(f32::from(space::S8)))
        .text_color(paint(theme, Some(Token::InkMuted)))
        .child(value.into())
}

fn app_row(
    index: usize,
    row: &Row,
    down: bool,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let open = row.url.clone().map(|url| {
        let on_press = Rc::clone(on_press);
        Button::new(("app-open", index), "Open", theme)
            .in_bar()
            .on_press(APPS_OPEN, move |_, window, cx| {
                on_press(Press::Open(url.clone()), window, cx);
            })
    });
    let log = {
        let on_press = Rc::clone(on_press);
        let pressed = row.clone();
        Button::new(("app-log", index), "Log", theme)
            .in_bar()
            .on_press(APPS_LOG, move |_, window, cx| {
                on_press(Press::AppLog(pressed.clone()), window, cx);
            })
    };
    let toggle = {
        let on_press = Rc::clone(on_press);
        let pressed = row.clone();
        Button::new(("app-toggle", index), row.toggle.label(), theme)
            .in_bar()
            .disabled(down || row.blocked)
            .on_press(row.toggle.control(), move |_, window, cx| {
                on_press(Press::App(pressed.clone()), window, cx);
            })
    };

    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S6)))
        .child(
            div()
                .w(px(96.0))
                .truncate()
                .typeset(text::LABEL_STRONG)
                .child(row.label.clone()),
        )
        .child(
            div()
                .w(px(48.0))
                .text_color(paint(theme, Some(Token::InkMuted)))
                .child(row.port.map_or_else(String::new, |port| format!(":{port}"))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(paint(
                    theme,
                    Some(if row.on { Token::Ink } else { Token::InkMuted }),
                ))
                .child(row.state),
        )
        .children(open)
        .child(log)
        .child(toggle)
}

pub(crate) struct Panel<'a> {
    pub(crate) menu: &'a Menu,
    pub(crate) uses: Option<&'a str>,
    pub(crate) down: bool,
    pub(crate) note: Option<&'a str>,
}

pub(crate) fn panel(panel: &Panel<'_>, theme: &Theme, on_press: &OnPress) -> impl IntoElement {
    let close = Rc::clone(on_press);
    let rows: Vec<_> = panel
        .menu
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| app_row(index, row, panel.down, theme, on_press))
        .collect();
    for problem in &panel.menu.problems {
        lines_view::fault(problem);
    }
    let empty = panel.note.map(|note| muted(note, theme));

    surface(div(), theme, radius::POPUP)
        .id("apps-menu")
        .occlude()
        .w(px(480.0))
        .max_h(px(420.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .py(px(f32::from(space::S8)))
        .on_mouse_down_out(move |_, window, cx| close(Press::CloseApps, window, cx))
        .children(rows)
        .children(empty)
        .children(panel.uses.map(|uses| muted(uses, theme)))
}
