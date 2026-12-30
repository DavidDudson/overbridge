//! One line of free text such as a name, a path or a search.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Entity, Focusable as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px, svg,
};
use gpui_component::input::{Input, InputState};
use gpui_component::{ActiveTheme as _, FocusableExt as _, Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use super::{paint, ringed_field};
use crate::agent_status::AgentState;
use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy)]
enum Validity {
    Valid,
    Invalid,
}

/// The field and its focus ring share it.
const fn look(focused: bool, validity: Validity) -> (Token, Option<Token>) {
    let ring = if focused { Some(Token::Focus) } else { None };
    let border = match (validity, focused) {
        (Validity::Invalid, _) => Token::StatusFailed,
        (Validity::Valid, true) => Token::Focus,
        (Validity::Valid, false) => Token::Edge,
    };
    (border, ring)
}

#[derive(IntoElement)]
pub(crate) struct TextField {
    state: Entity<InputState>,
    label: SharedString,
    theme: Theme,
    icon: Option<Lucide>,
    error: Option<SharedString>,
    code: bool,
    disabled: bool,
    show_focus: bool,
}

impl TextField {
    /// `state` holds the text and placeholder; the caller subscribes to it for changes.
    pub(crate) fn new(
        state: &Entity<InputState>,
        label: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            state: state.clone(),
            label: label.into(),
            theme: theme.clone(),
            icon: None,
            error: None,
            code: false,
            disabled: false,
            show_focus: false,
        }
    }

    pub(crate) const fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(crate) fn error(mut self, message: impl Into<SharedString>) -> Self {
        self.error = Some(message.into());
        self
    }

    /// No label line above, for a bar whose field says what it is by its placeholder.
    pub(crate) fn bare(mut self) -> Self {
        self.label = SharedString::default();
        self
    }

    /// For branches, paths and commands.
    pub(crate) const fn code(mut self) -> Self {
        self.code = true;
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
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.show_focus || self.state.read(cx).focus_handle(cx).is_focused(window);
        let colour = |token| paint(&self.theme, Some(token));
        let validity = if self.error.is_some() {
            Validity::Invalid
        } else {
            Validity::Valid
        };
        let (border, ring) = look(focused, validity);
        let style = if self.code { text::CODE } else { text::LABEL };
        let ink = if self.disabled {
            Token::InkMuted
        } else {
            Token::InkBright
        };
        let input = Input::new(&self.state)
            .disabled(self.disabled)
            .focus_ring(false)
            .h(px(f32::from(size::CONTROL)))
            .rounded(px(f32::from(radius::CONTROL)))
            .bg(colour(Token::Deck))
            .border_color(colour(border))
            .text_size(px(f32::from(style.size)))
            .text_color(colour(ink))
            .when(self.code, |input| {
                input.font_family(cx.theme().mono_font_family.clone())
            })
            .when_some(self.icon, |input, icon| {
                input.prefix(Icon::new(icon).small().text_color(colour(Token::InkMuted)))
            });
        let caption = |token| {
            div()
                .text_size(px(f32::from(text::CAPTION.size)))
                .line_height(px(f32::from(text::CAPTION.line_height)))
                .text_color(colour(token))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S4)))
            .when(!self.label.is_empty(), |field| {
                field.child(
                    div()
                        .text_size(px(f32::from(text::LABEL.size)))
                        .line_height(px(f32::from(text::LABEL.line_height)))
                        .text_color(colour(Token::Ink))
                        .child(self.label),
                )
            })
            .child(ringed_field(input, ring.map(colour)))
            .when_some(self.error, |field, message| {
                let glyph = svg()
                    .path(AgentState::Failed.glyph().rest())
                    .flex_none()
                    .size(px(f32::from(text::CAPTION.size)))
                    .text_color(colour(Token::StatusFailed));
                field.child(
                    caption(Token::StatusFailed)
                        .flex()
                        .items_center()
                        .gap(px(f32::from(space::S4)))
                        .child(glyph)
                        .child(message),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_error_keeps_its_outline_and_focus_adds_the_ring() {
        let cases = [
            (false, Validity::Valid, Token::Edge, None),
            (true, Validity::Valid, Token::Focus, Some(Token::Focus)),
            (false, Validity::Invalid, Token::StatusFailed, None),
            (
                true,
                Validity::Invalid,
                Token::StatusFailed,
                Some(Token::Focus),
            ),
        ];

        for (focused, validity, border, ring) in cases {
            assert_eq!(
                look(focused, validity),
                (border, ring),
                "{focused} {validity:?}"
            );
        }
    }
}
