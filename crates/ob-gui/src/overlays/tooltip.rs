//! `Tooltip`: names an icon button or shows text cut short. It holds no link, button or the only copy of anything.

use gpui::{
    AnyElement, AnyView, App, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, deferred, div, px,
};
use gpui_component::tooltip::Tooltip as LibraryTooltip;
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};

use super::key_hint::KeyHint;
use super::surface;
use crate::controls::{focus_within, paint};
use crate::fonts::Typeset as _;

/// The phrase and its optional hint, as both surfaces lay them out.
fn content(label: SharedString, key: Option<SharedString>, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .typeset(text::CAPTION)
        .text_color(paint(theme, Some(Token::InkBright)))
        .child(label)
        .children(key.map(|key| KeyHint::new(&key, theme)))
}

/// The tooltip drawn in place: what keyboard focus shows, and the gallery.
pub(crate) fn tip(label: impl Into<SharedString>, key: Option<&str>, theme: &Theme) -> Div {
    let key = key.map(|key| SharedString::from(key.to_owned()));
    surface(div(), theme, radius::CONTROL)
        .flex_none()
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .child(content(label.into(), key, theme))
}

/// The library's tooltip, under the pointer, dressed as [`tip`].
fn hovered(
    label: SharedString,
    key: Option<SharedString>,
    theme: Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let dressed = theme.clone();
    let tooltip = LibraryTooltip::element(move |_, _| content(label.clone(), key.clone(), &theme));
    surface(tooltip, &dressed, radius::CONTROL).build(window, cx)
}

/// A control with its name: on hover after the usual delay, and at once while the keyboard is on it.
#[derive(IntoElement)]
pub(crate) struct Tooltip {
    id: ElementId,
    control: AnyElement,
    label: SharedString,
    key: Option<SharedString>,
    theme: Theme,
    show: bool,
}

impl Tooltip {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        control: impl IntoElement,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            control: control.into_any_element(),
            label: label.into(),
            key: None,
            theme: theme.clone(),
            show: false,
        }
    }

    pub(crate) fn key(mut self, key: &str) -> Self {
        self.key = Some(SharedString::from(key.to_owned()));
        self
    }

    /// Draws the focused tooltip without focus, for the gallery.
    pub(crate) const fn show_focus(mut self, show: bool) -> Self {
        self.show = show;
        self
    }
}

impl RenderOnce for Tooltip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (handle, focused) = focus_within(self.id.clone(), window, cx);
        let shown = (self.show || focused)
            .then(|| tip(self.label.clone(), self.key.as_deref(), &self.theme));
        let Self {
            id,
            control,
            label,
            key,
            theme,
            ..
        } = self;
        div()
            .id(id)
            .flex()
            .flex_col()
            .flex_none()
            .items_start()
            .track_focus(&handle)
            .child(control)
            // The anchor takes its place from a holder in the flow: on its own it would cover the control.
            .children(shown.map(|tip| {
                div().child(deferred(anchored().snap_to_window().child(tip)))
            }))
            .tooltip(move |window, cx| {
                hovered(label.clone(), key.clone(), theme.clone(), window, cx)
            })
    }
}
