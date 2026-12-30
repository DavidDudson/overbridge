//! The "Comments for the agent" list under what is commented on, and the pin that numbers each comment.

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::fonts::Typeset as _;

pub(crate) fn pin(theme: &Theme, number: usize) -> AnyElement {
    div()
        .flex_none()
        .min_w(px(f32::from(space::S16)))
        .px(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::POPUP)))
        .bg(rgb(theme.color(Token::Primary).hex()))
        .text_color(rgb(theme.color(Token::PrimaryInk).hex()))
        .typeset(text::LABEL)
        .child(number.to_string())
        .into_any_element()
}

pub(crate) struct Entry {
    pub(crate) number: usize,
    /// What it is on, when the pin alone does not say.
    pub(crate) target: Option<String>,
    pub(crate) body: String,
    pub(crate) state: &'static str,
}

/// One held comment, clickable; the caller gives it its press.
pub(crate) fn entry(theme: &Theme, prefix: &str, entry: Entry) -> Stateful<gpui::Div> {
    let selector = format!("{prefix}-comment-{}", entry.number);
    let muted = rgb(theme.color(Token::InkMuted).hex());

    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex()
        .flex_row()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .clickable(theme)
        .child(pin(theme, entry.number))
        .children(entry.target.map(|target| {
            div()
                .flex_none()
                .max_w(px(f32::from(size::USAGE_PANEL) / 2.0))
                .truncate()
                .text_color(muted)
                .child(target)
        }))
        .child(div().flex_1().min_w_0().child(entry.body))
        .child(div().flex_none().text_color(muted).child(entry.state))
}

pub(crate) struct Dock {
    /// Names the dock's elements.
    pub(crate) prefix: &'static str,
    pub(crate) hint: Option<&'static str>,
    pub(crate) send: Option<Button>,
    pub(crate) rows: Vec<AnyElement>,
    /// What the comment being written is on, and its text so far.
    pub(crate) draft: Option<(String, String)>,
}

pub(crate) fn dock(theme: &Theme, dock: Dock) -> AnyElement {
    let muted = rgb(theme.color(Token::InkMuted).hex());
    let line = rgb(theme.color(Token::Line).hex());
    let prefix = dock.prefix;

    div()
        .flex_none()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(line)
        .typeset(text::LABEL)
        .text_color(rgb(theme.color(Token::Ink).hex()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(f32::from(space::S8)))
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S8)))
                .child("Comments for the agent")
                .child(div().flex_1().text_color(muted).children(dock.hint))
                .children(dock.send),
        )
        .child(
            div()
                .id(SharedString::from(format!("{prefix}-comments")))
                .max_h(px(f32::from(size::USAGE_PANEL) / 2.0))
                .overflow_y_scroll()
                .children(dock.rows),
        )
        .children(dock.draft.map(|(target, body)| {
            let selector = format!("{prefix}-draft");

            div()
                .debug_selector(move || selector)
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S8)))
                .border_t_1()
                .border_color(line)
                .child(
                    div()
                        .truncate()
                        .text_color(muted)
                        .child(format!("New comment on {target}")),
                )
                .child(div().child(format!("{body}▏")))
        }))
        .into_any_element()
}
