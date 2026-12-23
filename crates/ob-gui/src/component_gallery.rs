//! The component section of the gallery: each widget of the library as the theme draws it. A ticket that brings in a
//! widget adds it to [`WIDGETS`].

use gpui::{
    AnyElement, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    div, px,
};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::switch::Switch;
use gpui_component::tag::Tag;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const NAME_WIDTH: f32 = 90.0;

/// A row of the section: the widget's name and its states.
type Widget = (&'static str, fn() -> Vec<AnyElement>);

const WIDGETS: [Widget; 3] = [("Button", buttons), ("Switch", switches), ("Tag", tags)];

fn buttons() -> Vec<AnyElement> {
    vec![
        Button::new("gallery-primary")
            .primary()
            .label("Primary")
            .into_any_element(),
        Button::new("gallery-secondary")
            .secondary()
            .label("Secondary")
            .into_any_element(),
        Button::new("gallery-danger")
            .danger()
            .label("Danger")
            .into_any_element(),
        Button::new("gallery-ghost")
            .ghost()
            .label("Ghost")
            .into_any_element(),
        Button::new("gallery-disabled")
            .primary()
            .disabled(true)
            .label("Disabled")
            .into_any_element(),
    ]
}

fn switches() -> Vec<AnyElement> {
    vec![
        Switch::new("gallery-on")
            .checked(true)
            .label("On")
            .into_any_element(),
        Switch::new("gallery-off").label("Off").into_any_element(),
    ]
}

fn tags() -> Vec<AnyElement> {
    [
        (Tag::primary(), "Primary"),
        (Tag::success(), "Success"),
        (Tag::warning(), "Warning"),
        (Tag::danger(), "Danger"),
    ]
    .into_iter()
    .map(|(tag, label)| tag.child(label).into_any_element())
    .collect()
}

/// The section, one row a widget.
pub(crate) fn section() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .gap(px(GAP))
        .p(px(PAD))
        .children(WIDGETS.iter().map(|(name, states)| {
            div()
                .flex()
                .items_center()
                .gap(px(GAP))
                .child(div().w(px(NAME_WIDTH)).child(*name))
                .children(states())
        }))
}
