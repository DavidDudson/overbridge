//! For a setting that applies at once; one that applies on confirm takes a [`super::checkbox::Checkbox`].

use gpui::prelude::FluentBuilder as _;
use std::rc::Rc;

use crate::click_log::{self, Press as _};
use crate::controls::clickable::Clickable as _;
use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{Disableable as _, FocusableExt as _};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use super::{focus_within, paint, ringed};

type OnChange = Box<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Switch {
    id: ElementId,
    label: SharedString,
    name: Option<SharedString>,
    theme: Theme,
    checked: bool,
    disabled: bool,
    show_focus: bool,
    on_change: Option<(ControlId, OnChange)>,
}

impl Switch {
    /// `label` reads true when on.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        checked: bool,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: None,
            theme: theme.clone(),
            checked,
            disabled: false,
            show_focus: false,
            on_change: None,
        }
    }

    /// What a screen reader calls it, where the label alone does not say which switch it is.
    pub(crate) fn accessible_name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub(crate) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// For the gallery.
    pub(crate) const fn show_focus(mut self, show: bool) -> Self {
        self.show_focus = show;
        self
    }

    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some((control, Box::new(handler)));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (focus, focused) = focus_within(self.id.clone(), window, cx);
        let colour = |token| paint(&self.theme, Some(token));
        let on_change = self
            .on_change
            .map(|(control, handler)| (control, Rc::new(handler)));
        // The library sets its own label at 14px against the top of the row, so the label is drawn here.
        let track = gpui_component::switch::Switch::new(self.id.clone())
            .checked(self.checked)
            .disabled(self.disabled)
            .focus_ring(false)
            .accessibility_label(self.name.unwrap_or_else(|| self.label.clone()))
            .when(!self.disabled, gpui::Styled::cursor_pointer);
        let track = match on_change.clone() {
            Some((control, handler)) => track.on_change(move |next, window, cx| {
                click_log::record(control, window, cx);
                handler(next, window, cx);
            }),
            None => track,
        };
        let ink = if self.disabled {
            Token::InkMuted
        } else {
            Token::Ink
        };
        let label = div()
            .id((self.id.clone(), "label"))
            .text_size(px(f32::from(text::LABEL.size)))
            .line_height(px(f32::from(text::LABEL.line_height)))
            .text_color(colour(ink))
            .child(self.label);
        let label = match on_change.filter(|_| !self.disabled) {
            Some((control, handler)) => {
                let next = !self.checked;
                label
                    .clickable(&self.theme)
                    .on_press(control, move |_, window, cx| handler(&next, window, cx))
            }
            None => label,
        };
        let row = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .h(px(f32::from(size::CONTROL)))
            .px(px(f32::from(space::S4)))
            .child(track)
            .child(label)
            // A click beside the track must not focus the wrapper, where Space and Enter would reach no switch.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        let ring = (self.show_focus || focused).then(|| colour(Token::Focus));
        ringed(row, ring).track_focus(&focus)
    }
}
