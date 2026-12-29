//! For toolbars, pane headers and row actions. Anything that starts, stops, merges or deletes takes a
//! [`super::button::Button`] with text instead.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, px,
};
use gpui_component::button::{ButtonCustomVariant, ButtonVariants as _};
use gpui_component::{Disableable as _, FocusableExt as _, Icon, Sizable as _};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{radius, size};
use ob_gui_api::{Theme, Token};

use super::{paint, ring_token, ringed};
use crate::click_log;
use crate::lucide::Lucide;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

const DISABLED_OPACITY: f32 = 0.45;

/// No token paints nothing.
const fn look(on: Option<bool>, disabled: bool) -> (Option<Token>, Token, Option<Token>, Token) {
    let fill = match on {
        Some(true) => Some(Token::Selected),
        _ => None,
    };
    if disabled {
        return (fill, Token::InkMuted, fill, Token::InkMuted);
    }
    match on {
        Some(true) => (fill, Token::InkBright, fill, Token::InkBright),
        _ => (fill, Token::InkMuted, Some(Token::Hull), Token::InkBright),
    }
}

#[derive(IntoElement)]
pub(crate) struct IconButton {
    id: ElementId,
    icon: Lucide,
    name: SharedString,
    theme: Theme,
    on: Option<bool>,
    disabled: bool,
    show_focus: bool,
    tipped: bool,
    on_click: Option<OnClick>,
}

impl IconButton {
    /// `name` is the action, with its shortcut: the tooltip and the accessible label.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        icon: Lucide,
        name: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            theme: theme.clone(),
            on: None,
            disabled: false,
            show_focus: false,
            tipped: true,
            on_click: None,
        }
    }

    pub(crate) const fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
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

    /// Drops its own tooltip so a wrapping [`crate::overlays::tooltip::Tooltip`] can show on hover. The name stays as the
    /// accessible label.
    pub(crate) const fn untipped(mut self) -> Self {
        self.tipped = false;
        self
    }

    pub(crate) fn on_press(
        mut self,
        control: ControlId,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(move |event, window, cx| {
            click_log::record(control, window, cx);
            handler(event, window, cx);
        }));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let (fill, glyph, hover_fill, hover_glyph) = look(self.on, self.disabled);
        let colour = |token| paint(&self.theme, token);
        let variant = ButtonCustomVariant::new(cx)
            .foreground(colour(Some(glyph)))
            .hover_foreground(colour(Some(hover_glyph)))
            .hover(colour(hover_fill))
            .active(colour(hover_fill));
        let pressed = colour(Some(hover_glyph));
        let button = gpui_component::button::Button::new(self.id)
            .custom(variant)
            .track_focus(&focus)
            .focus_ring(false)
            .disabled(self.disabled)
            .size(px(f32::from(size::CONTROL_BAR)))
            .p_0()
            .rounded(px(f32::from(radius::CONTROL)))
            .bg(colour(fill))
            .when(!self.disabled, gpui::Styled::cursor_pointer)
            // The pressed text takes the variant's resting colour, not the hover one.
            .active(move |style| style.text_color(pressed))
            .child(Icon::new(self.icon).with_size(px(f32::from(size::ICON))));
        let button = match self.on {
            Some(on) => button.toggled(on),
            None => button,
        };
        // The glyph rests muted already, so a disabled one fades.
        let button = if self.disabled {
            button
                .text_color(colour(Some(glyph)))
                .opacity(DISABLED_OPACITY)
        } else {
            button
        };
        // The library takes an unlabelled button's name from its tooltip, so a label too would say it twice.
        let button = if self.tipped {
            button.tooltip(self.name)
        } else {
            button.accessibility_label(self.name)
        };
        let button = match self.on_click {
            Some(handler) => button.on_click(handler),
            None => button,
        };
        let ring = (self.show_focus || focused).then(|| paint(&self.theme, Some(ring_token(fill))));
        ringed(button, ring)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_toggle_that_is_on_fills_selected_and_a_disabled_one_never_lifts() {
        use Token::{Hull, InkBright, InkMuted, Selected};
        let cases = [
            (None, false, (None, InkMuted, Some(Hull), InkBright)),
            (Some(false), false, (None, InkMuted, Some(Hull), InkBright)),
            (
                Some(true),
                false,
                (Some(Selected), InkBright, Some(Selected), InkBright),
            ),
            (None, true, (None, InkMuted, None, InkMuted)),
            (
                Some(true),
                true,
                (Some(Selected), InkMuted, Some(Selected), InkMuted),
            ),
        ];

        for (on, disabled, expected) in cases {
            assert_eq!(look(on, disabled), expected, "{on:?} {disabled}");
        }
    }
}
