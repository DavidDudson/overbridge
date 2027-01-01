use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, ElementId, FocusHandle, FontWeight, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div, px,
};
use gpui_component::button::{ButtonCustomVariant, ButtonVariants as _};
use gpui_component::{Disableable as _, FocusableExt as _, Icon, Sizable as _};
use ob_gui_api::control_ids::ControlId;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use super::{paint, ring_token, ringed, ringed_field};
use crate::click_log;
use crate::lucide::Lucide;

const PRIMARY_HOVER_OPACITY: f32 = 0.8;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Variant {
    /// The view's one default action, performed by Enter.
    Primary,
    Secondary,
    /// A dismissal beside a primary.
    Ghost,
    /// Only inside a dialog that names what is lost.
    Danger,
    /// The title bar's bell, with no border in any state.
    Bell(Bell),
    /// The title bar's milestones control, with no border in any state; lit while it announces one, and as wide as
    /// what holds it.
    Bare {
        lit: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bell {
    /// Nothing needs you.
    Quiet,
    Lit,
    /// The filled half of a blink.
    Flash,
}

/// No token paints nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    fill: Option<Token>,
    border: Option<Token>,
    label: Token,
    hover_fill: Option<Token>,
    hover_border: Option<Token>,
}

const fn look(variant: Variant, disabled: bool) -> Look {
    let (fill, border, label) = match variant {
        Variant::Primary => (
            Some(Token::Primary),
            Some(Token::Primary),
            Token::PrimaryInk,
        ),
        Variant::Secondary => (Some(Token::Deck), Some(Token::Edge), Token::InkBright),
        Variant::Ghost | Variant::Bare { lit: true } => (None, None, Token::InkBright),
        Variant::Danger => (
            Some(Token::Deck),
            Some(Token::StatusFailed),
            Token::StatusFailed,
        ),
        Variant::Bell(Bell::Quiet) | Variant::Bare { lit: false } => (None, None, Token::InkMuted),
        Variant::Bell(Bell::Lit) => (None, None, Token::StatusAttention),
        Variant::Bell(Bell::Flash) => (Some(Token::StatusAttention), None, Token::Deck),
    };
    if disabled {
        let (fill, border) = match variant {
            Variant::Ghost | Variant::Bell(_) | Variant::Bare { .. } => (None, None),
            Variant::Primary | Variant::Secondary | Variant::Danger => {
                (Some(Token::Deck), Some(Token::Line))
            }
        };
        return Look {
            fill,
            border,
            label: Token::InkMuted,
            hover_fill: fill,
            hover_border: border,
        };
    }
    // A button on a hovered row already sits on hull, so the border has to show the hover too.
    let hover_fill = match variant {
        // Hull under the flash's deck label is unreadable.
        Variant::Primary | Variant::Bell(Bell::Flash) => fill,
        Variant::Secondary
        | Variant::Ghost
        | Variant::Danger
        | Variant::Bell(Bell::Quiet | Bell::Lit)
        | Variant::Bare { .. } => Some(Token::Hull),
    };
    let hover_border = match variant {
        Variant::Bell(_) | Variant::Bare { .. } => None,
        Variant::Primary | Variant::Secondary | Variant::Ghost | Variant::Danger => {
            Some(Token::InkBright)
        }
    };
    Look {
        fill,
        border,
        label,
        hover_fill,
        hover_border,
    }
}

#[derive(IntoElement)]
pub(crate) struct Button {
    id: ElementId,
    label: SharedString,
    theme: Theme,
    variant: Variant,
    icon: Option<Lucide>,
    disabled: bool,
    show_focus: bool,
    bar: bool,
    handle: Option<FocusHandle>,
    on_click: Option<OnClick>,
}

impl Button {
    /// `label` starts with a verb, in sentence case.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            theme: theme.clone(),
            variant: Variant::Secondary,
            icon: None,
            disabled: false,
            show_focus: false,
            bar: false,
            handle: None,
            on_click: None,
        }
    }

    pub(crate) const fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub(crate) const fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(crate) const fn in_bar(mut self) -> Self {
        self.bar = true;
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

    /// So an overlay can start on it.
    pub(crate) fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// As [`Button::on_press`], but the second click of a double click neither records nor runs.
    pub(crate) fn on_single_press(
        mut self,
        control: ControlId,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(move |event, window, cx| {
            if event.click_count() <= 1 {
                click_log::record(control, window, cx);
                handler(event, window, cx);
            }
        }));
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

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.handle.unwrap_or_else(|| {
            window
                .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let (height, pad) = if self.bar {
            (size::CONTROL_BAR, space::S12)
        } else {
            (size::CONTROL, size::BUTTON_PAD)
        };
        let look = look(self.variant, self.disabled);
        let fills = self.variant == Variant::Bare { lit: true };
        let pad = if fills { space::S4 } else { pad };
        let colour = |token| paint(&self.theme, token);
        let label = colour(Some(look.label));
        let style = if self.variant == Variant::Primary {
            text::LABEL_STRONG
        } else {
            text::LABEL
        };
        // Hull under `PrimaryInk` is unreadable in high contrast, so a primary dims its own fill.
        let hover_opacity = if self.variant == Variant::Primary && !self.disabled {
            PRIMARY_HOVER_OPACITY
        } else {
            1.0
        };
        // The library takes a custom variant's hover border from its base colour.
        let variant = ButtonCustomVariant::new(cx)
            .color(colour(look.hover_border))
            .foreground(label)
            .hover(colour(look.hover_fill).opacity(hover_opacity))
            .active(colour(look.hover_fill).opacity(hover_opacity));
        let content = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .text_size(px(f32::from(style.size)))
            .line_height(px(f32::from(style.line_height)))
            .font_weight(FontWeight(f32::from(style.weight)))
            .children(
                self.icon
                    .map(|icon| Icon::new(icon).with_size(px(f32::from(size::ICON)))),
            )
            .map(|content| {
                if fills {
                    content
                        .w_full()
                        .min_w_0()
                        .justify_center()
                        .child(div().min_w_0().truncate().child(self.label.clone()))
                } else {
                    content.child(self.label.clone())
                }
            });
        let button = gpui_component::button::Button::new(self.id)
            .custom(variant)
            .track_focus(&focus)
            .focus_ring(false)
            .disabled(self.disabled)
            .accessibility_label(self.label)
            .when(fills, gpui::Styled::w_full)
            .h(px(f32::from(height)))
            .px(px(f32::from(pad)))
            .rounded(px(f32::from(radius::CONTROL)))
            .border_1()
            .border_color(colour(look.border))
            .when(!self.disabled, gpui::Styled::cursor_pointer)
            .bg(colour(look.fill))
            .text_color(label)
            .child(content);
        let button = match self.on_click {
            Some(handler) => button.on_click(handler),
            None => button,
        };
        let ring =
            (self.show_focus || focused).then(|| paint(&self.theme, Some(ring_token(look.fill))));
        if fills {
            ringed_field(button, ring)
        } else {
            ringed(button, ring)
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_bare_button_never_draws_a_border_and_brightens_when_lit() {
        let looks = [false, true].map(|lit| {
            let look = look(Variant::Bare { lit }, false);
            (look.border, look.label, look.hover_border)
        });

        assert_eq!(
            looks,
            [
                (None, Token::InkMuted, None),
                (None, Token::InkBright, None)
            ]
        );
    }

    #[test]
    fn each_variant_takes_the_design_systems_tokens() {
        use Token::{Deck, Edge, Hull, InkBright, InkMuted, Line, Primary, PrimaryInk};
        const FAILED: Token = Token::StatusFailed;
        // (variant, disabled, fill, border, label, hover fill, hover border)
        let cases = [
            (
                Variant::Bell(Bell::Quiet),
                false,
                None,
                None,
                InkMuted,
                Some(Hull),
                None,
            ),
            (
                Variant::Bell(Bell::Lit),
                false,
                None,
                None,
                Token::StatusAttention,
                Some(Hull),
                None,
            ),
            (
                Variant::Bell(Bell::Flash),
                false,
                Some(Token::StatusAttention),
                None,
                Deck,
                Some(Token::StatusAttention),
                None,
            ),
            (
                Variant::Primary,
                false,
                Some(Primary),
                Some(Primary),
                PrimaryInk,
                Some(Primary),
                Some(InkBright),
            ),
            (
                Variant::Secondary,
                false,
                Some(Deck),
                Some(Edge),
                InkBright,
                Some(Hull),
                Some(InkBright),
            ),
            (
                Variant::Ghost,
                false,
                None,
                None,
                InkBright,
                Some(Hull),
                Some(InkBright),
            ),
            (
                Variant::Danger,
                false,
                Some(Deck),
                Some(FAILED),
                FAILED,
                Some(Hull),
                Some(InkBright),
            ),
            (
                Variant::Primary,
                true,
                Some(Deck),
                Some(Line),
                InkMuted,
                Some(Deck),
                Some(Line),
            ),
            (Variant::Ghost, true, None, None, InkMuted, None, None),
            (
                Variant::Danger,
                true,
                Some(Deck),
                Some(Line),
                InkMuted,
                Some(Deck),
                Some(Line),
            ),
        ];

        for (variant, disabled, fill, border, label, hover_fill, hover_border) in cases {
            let expected = Look {
                fill,
                border,
                label,
                hover_fill,
                hover_border,
            };

            assert_eq!(look(variant, disabled), expected, "{variant:?} {disabled}");
        }
    }
}
