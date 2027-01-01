//! The caller keeps the text and select states, subscribes to Enter (`PressEnter`) and carries out each [`ComposerAction`].

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Entity, Focusable as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{
    COMPOSER_ATTACH, COMPOSER_SEND, COMPOSER_SEND_NOW, COMPOSER_STOP, COMPOSER_UNQUEUE, ControlId,
};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::controls::select::{self, Select};
use crate::controls::{paint, ringed_field};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComposerAction {
    Attach,
    Send,
    Stop,
    SendNow,
    Unqueue,
}

impl ComposerAction {
    const fn control(self) -> ControlId {
        match self {
            Self::Attach => COMPOSER_ATTACH,
            Self::Send => COMPOSER_SEND,
            Self::Stop => COMPOSER_STOP,
            Self::SendNow => COMPOSER_SEND_NOW,
            Self::Unqueue => COMPOSER_UNQUEUE,
        }
    }
}

/// The options are those its state was made with.
#[derive(Debug, Clone)]
pub(crate) struct Picker {
    pub(crate) state: Entity<select::State>,
    pub(crate) options: Vec<SharedString>,
}

const fn placeholder(running: bool) -> &'static str {
    if running {
        "Queue a follow-up. It sends when this turn ends."
    } else {
        "Message the agent"
    }
}

/// Action, label, look, icon, off.
fn primary(running: bool, draft: &str) -> (ComposerAction, &'static str, Variant, Lucide, bool) {
    if running {
        (
            ComposerAction::Stop,
            "Stop",
            Variant::Secondary,
            Lucide::Square,
            false,
        )
    } else {
        (
            ComposerAction::Send,
            "Send",
            Variant::Primary,
            Lucide::ArrowUp,
            draft.trim().is_empty(),
        )
    }
}

type OnAction = Rc<dyn Fn(ComposerAction, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct Composer {
    id: SharedString,
    input: Entity<TextareaState>,
    agent: Option<Picker>,
    permission: Picker,
    attach: bool,
    theme: Theme,
    branch: Option<SharedString>,
    queued: Option<SharedString>,
    running: bool,
    show_focus: bool,
    on_action: Option<OnAction>,
}

impl Composer {
    /// Two rows growing to ten; Enter sends and Shift+Enter makes a new line.
    pub(crate) fn input(window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .submit_on_enter(true)
                .placeholder(placeholder(false))
        })
    }

    pub(crate) fn new(
        id: impl Into<SharedString>,
        input: &Entity<TextareaState>,
        permission: Picker,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            input: input.clone(),
            agent: None,
            permission,
            attach: false,
            theme: theme.clone(),
            branch: None,
            queued: None,
            running: false,
            show_focus: false,
            on_action: None,
        }
    }

    /// Which agent answers, where more than one can.
    pub(crate) fn agent(mut self, picker: Picker) -> Self {
        self.agent = Some(picker);
        self
    }

    /// Offers to attach a file.
    pub(crate) const fn attachable(mut self) -> Self {
        self.attach = true;
        self
    }

    pub(crate) fn branch(mut self, branch: impl Into<SharedString>) -> Self {
        self.branch = Some(branch.into());
        self
    }

    /// Stop takes Send's place.
    pub(crate) const fn running(mut self, running: bool) -> Self {
        self.running = running;
        self
    }

    /// Waiting for the turn to end.
    pub(crate) fn queued(mut self, message: impl Into<SharedString>) -> Self {
        self.queued = Some(message.into());
        self
    }

    /// For the gallery.
    pub(crate) const fn show_focus(mut self, show: bool) -> Self {
        self.show_focus = show;
        self
    }

    pub(crate) fn on_action(
        mut self,
        handler: impl Fn(ComposerAction, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_action = Some(Rc::new(handler));
        self
    }

    fn part(&self, name: &str) -> SharedString {
        format!("{}-{name}", self.id).into()
    }

    fn click(&self, action: ComposerAction) -> impl Fn(&mut Window, &mut App) + use<> {
        let handler = self.on_action.clone();
        move |window, cx| {
            if let Some(handler) = &handler {
                handler(action, window, cx);
            }
        }
    }

    fn queued_row(&self, message: SharedString) -> impl IntoElement + use<> {
        let colour = |token| paint(&self.theme, Some(token));
        let send = self.click(ComposerAction::SendNow);
        let unqueue = self.click(ComposerAction::Unqueue);
        div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .py(px(f32::from(space::S4)))
            .border_t_1()
            .border_color(colour(Token::Line))
            .child(
                div()
                    .flex_none()
                    .typeset(text::CAPTION)
                    .text_color(colour(Token::InkMuted))
                    .child("Next"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .typeset(text::LABEL)
                    .text_color(colour(Token::InkBright))
                    .child(message),
            )
            .child(
                Button::new(self.part("send-now"), "Send now", &self.theme)
                    .variant(Variant::Ghost)
                    .on_press(COMPOSER_SEND_NOW, move |_, window, cx| send(window, cx)),
            )
            .child(
                IconButton::new(
                    self.part("unqueue"),
                    Lucide::Close,
                    "Remove the queued message",
                    &self.theme,
                )
                .on_press(COMPOSER_UNQUEUE, move |_, window, cx| unqueue(window, cx)),
            )
    }

    fn footer(&self, draft: &str) -> impl IntoElement + use<> {
        let colour = |token| paint(&self.theme, Some(token));
        let pick = |picker: &Picker, label: &'static str| {
            Select::new(&picker.state, &picker.options, label, &self.theme).inline()
        };
        let branch = self.branch.clone().map(|branch| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(f32::from(space::S4)))
                .text_color(colour(Token::InkMuted))
                .child(Icon::new(Lucide::GitBranch).with_size(px(f32::from(size::ICON))))
                .child(div().truncate().typeset(text::READOUT).child(branch))
        });
        let attach = self.attach.then(|| {
            let attach = self.click(ComposerAction::Attach);
            IconButton::new(
                self.part("attach"),
                Lucide::Paperclip,
                "Attach a file",
                &self.theme,
            )
            .on_press(COMPOSER_ATTACH, move |_, window, cx| attach(window, cx))
        });
        let (action, label, variant, icon, off) = primary(self.running, draft);
        let act = self.click(action);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .children(attach)
            .children(self.agent.as_ref().map(|agent| pick(agent, "Agent")))
            .child(pick(&self.permission, "Permission mode"))
            .children(branch)
            .child(div().flex_1())
            .child(
                Button::new(self.part("primary"), label, &self.theme)
                    .variant(variant)
                    .icon(icon)
                    .disabled(off)
                    .on_press(action.control(), move |_, window, cx| act(window, cx)),
            )
    }
}

impl RenderOnce for Composer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The state has no placeholder getter, so remember which one it holds. Unknown at first: the input outlives this element.
        let key = ("composer-placeholder", self.input.entity_id());
        let shown = window.use_keyed_state(key, cx, |_, _| None);
        if *shown.read(cx) != Some(self.running) {
            let running = self.running;
            shown.update(cx, |shown, _| *shown = Some(running));
            self.input.update(cx, |input, cx| {
                input.set_placeholder(placeholder(running), window, cx);
            });
        }
        let input = self.input.read(cx);
        let draft = input.value();
        let focused = self.show_focus || input.focus_handle(cx).is_focused(window);
        let colour = |token| paint(&self.theme, Some(token));
        let textarea = Textarea::new(&self.input)
            .appearance(false)
            .aria_label("Message")
            .text_size(px(f32::from(text::READING.size)))
            .line_height(px(f32::from(text::READING.line_height)))
            .text_color(colour(Token::InkBright));
        let boxed = div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .p(px(f32::from(space::S12)))
            .rounded(px(f32::from(radius::CONTROL)))
            .border_1()
            .border_color(colour(if focused { Token::Focus } else { Token::Edge }))
            .child(textarea)
            .child(self.footer(&draft));
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(f32::from(size::READING)))
            .when_some(self.queued.clone(), |composer, message| {
                composer.child(self.queued_row(message))
            })
            .child(ringed_field(boxed, focused.then(|| colour(Token::Focus))))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn stop_takes_sends_place_while_a_turn_runs() {
        use ComposerAction::{Send, Stop};
        // (running, draft, action, off)
        let cases = [
            (false, "", Send, true),
            (false, " \n", Send, true),
            (false, "go", Send, false),
            (true, "", Stop, false),
            (true, "go", Stop, false),
        ];

        for (running, draft, action, off) in cases {
            let (does, .., disabled) = primary(running, draft);
            assert_eq!((does, disabled), (action, off), "{running} {draft:?}");
        }
    }
}
