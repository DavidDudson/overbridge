//! The component section of the gallery: each widget of the library as the theme draws it. A ticket that brings in a
//! widget adds it to [`WIDGETS`].

use gpui::{
    AnyElement, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::switch::Switch;
use gpui_component::tag::Tag;
use gpui_component::{Disableable as _, Icon, Sizable as _};
use ob_gui_api::Theme;
use ob_gui_api::metrics::size;

use crate::agent_status::{AgentState, AgentStatus};
use crate::lucide::Lucide;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const NAME_WIDTH: f32 = 90.0;

/// A row of the section: the widget's name and its states.
type Widget = (&'static str, fn(&Theme) -> Vec<AnyElement>);

const WIDGETS: [Widget; 5] = [
    ("Button", buttons),
    ("Switch", switches),
    ("Tag", tags),
    ("Icon", icons),
    ("AgentStatus", statuses),
];

fn buttons(_: &Theme) -> Vec<AnyElement> {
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

fn switches(_: &Theme) -> Vec<AnyElement> {
    vec![
        Switch::new("gallery-on")
            .checked(true)
            .label("On")
            .into_any_element(),
        Switch::new("gallery-off").label("Off").into_any_element(),
    ]
}

fn tags(_: &Theme) -> Vec<AnyElement> {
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

fn icons(_: &Theme) -> Vec<AnyElement> {
    Lucide::ALL
        .iter()
        .map(|icon| {
            Icon::new(*icon)
                .with_size(px(f32::from(size::ICON)))
                .into_any_element()
        })
        .collect()
}

fn statuses(theme: &Theme) -> Vec<AnyElement> {
    AgentState::ALL
        .into_iter()
        .map(|state| AgentStatus::new(state, theme).into_any_element())
        .collect()
}

/// The section, one row a widget.
pub(crate) fn section(theme: &Theme) -> Div {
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
                .flex_wrap()
                .items_center()
                .gap(px(GAP))
                .child(div().w(px(NAME_WIDTH)).child(*name))
                .children(states(theme))
        }))
}
