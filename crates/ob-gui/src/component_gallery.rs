//! The component section of the gallery: each control and library widget as the theme draws it. A ticket that brings in
//! one adds it to [`WIDGETS`].

use gpui::{
    AnyElement, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use gpui_component::switch::Switch;
use gpui_component::tag::Tag;
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::Theme;
use ob_gui_api::metrics::size;

use crate::agent_status::{AgentState, AgentStatus};
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::lucide::Lucide;

const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const NAME_WIDTH: f32 = 90.0;

/// A row of the section: the widget's name and its states.
type Widget = (&'static str, fn(&Theme) -> Vec<AnyElement>);

const WIDGETS: [Widget; 6] = [
    ("Button", buttons),
    ("IconButton", icon_buttons),
    ("Switch", switches),
    ("Tag", tags),
    ("Icon", icons),
    ("AgentStatus", statuses),
];

fn buttons(theme: &Theme) -> Vec<AnyElement> {
    let variants = [
        (Variant::Primary, "Primary"),
        (Variant::Secondary, "Secondary"),
        (Variant::Ghost, "Ghost"),
        (Variant::Danger, "Danger"),
    ];
    variants
        .into_iter()
        .flat_map(|(variant, name)| {
            let button = move |state: &str| {
                let id = SharedString::from(format!("gallery-{name}-{state}"));
                let label = if state.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name} {state}")
                };
                Button::new(id, label, theme).variant(variant)
            };
            [
                button("").on_click(|_, _, _| {}).into_any_element(),
                button("focused").show_focus(true).into_any_element(),
                button("disabled").disabled(true).into_any_element(),
            ]
        })
        .chain([Button::new("gallery-leading", "With icon", theme)
            .icon(Lucide::Plus)
            .into_any_element()])
        .collect()
}

fn icon_buttons(theme: &Theme) -> Vec<AnyElement> {
    let button = |id: &'static str| IconButton::new(id, Lucide::Settings, "Settings", theme);
    vec![
        button("gallery-icon")
            .on_click(|_, _, _| {})
            .into_any_element(),
        button("gallery-icon-off").on(false).into_any_element(),
        button("gallery-icon-on").on(true).into_any_element(),
        button("gallery-icon-focused")
            .show_focus(true)
            .into_any_element(),
        button("gallery-icon-disabled")
            .disabled(true)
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
