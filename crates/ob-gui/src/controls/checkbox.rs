//! For a setting that applies on confirm, as in a dialog; one that applies at once takes a [`super::switch::Switch`].

use crate::click_log;
use crate::controls::clickable::Clickable as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, InteractiveElement as _, IntoElement, RenderOnce, SharedString, Styled as _,
    Window, px,
};
use gpui_component::{Disableable as _, FocusableExt as _};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use super::{focus_within, paint, ringed};

type OnChange = Box<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Checkbox {
    id: ElementId,
    label: SharedString,
    theme: Theme,
    checked: bool,
    disabled: bool,
    show_focus: bool,
    on_change: Option<OnChange>,
}

impl Checkbox {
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
            theme: theme.clone(),
            checked,
            disabled: false,
            show_focus: false,
            on_change: None,
        }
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
        self.on_change = Some(Box::new(move |next, window, cx| {
            click_log::record(control, window, cx);
            handler(next, window, cx);
        }));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (focus, focused) = focus_within(self.id.clone(), window, cx);
        let widget = gpui_component::checkbox::Checkbox::new(self.id)
            .label(self.label)
            .checked(self.checked)
            .disabled(self.disabled)
            .focus_ring(false)
            .h(px(f32::from(size::CONTROL)))
            .px(px(f32::from(space::S4)))
            .items_center()
            .text_size(px(f32::from(text::LABEL.size)));
        let widget = match self.on_change {
            Some(handler) => widget.on_change(handler),
            None => widget,
        };
        let widget = widget.when(!self.disabled, |widget| widget.clickable(&self.theme));
        let ring = (self.show_focus || focused).then(|| paint(&self.theme, Some(Token::Focus)));
        ringed(widget, ring).track_focus(&focus)
    }
}
