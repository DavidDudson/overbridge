//! The one part that draws the hatch. It never takes the keyboard: the screen that has it binds the keys the buttons name.

use std::rc::Rc;

use gpui::{
    App, FontFeatures, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::{
    APPROVAL_APPROVE, APPROVAL_DENY, APPROVAL_DENY_WITH_NOTE, ControlId,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};
use ob_termtext::is_unsafe_code;

use crate::controls::button::{Button, Variant};
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::hatch::Hatch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Approve,
    Deny,
    DenyWithNote,
}

impl Decision {
    const fn control(self) -> ControlId {
        match self {
            Self::Approve => APPROVAL_APPROVE,
            Self::Deny => APPROVAL_DENY,
            Self::DenyWithNote => APPROVAL_DENY_WITH_NOTE,
        }
    }
}

/// Decision, id, label, look.
const ACTIONS: [(Decision, &str, &str, Variant); 3] = [
    (
        Decision::Approve,
        "approve",
        "Approve once",
        Variant::Primary,
    ),
    (Decision::Deny, "deny", "Deny", Variant::Secondary),
    (
        Decision::DenyWithNote,
        "note",
        "Deny with a note",
        Variant::Secondary,
    ),
];

/// Exactly as the agent will do it.
#[derive(Debug, Clone)]
pub(crate) enum Ask {
    Command(SharedString),
    Files(Vec<SharedString>),
}

impl Ask {
    const fn wants(&self) -> &'static str {
        match self {
            Self::Command(_) => "wants to run a command",
            Self::Files(_) => "wants to change files",
        }
    }

    /// Nothing is cut, and nothing that would hide or reorder the text is drawn as itself.
    fn exact(&self) -> String {
        match self {
            Self::Command(command) => visible(command, true),
            Self::Files(files) => files
                .iter()
                .map(|file| visible(file, false))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// Zero-width characters make two different texts look the same.
const fn zero_width(letter: char) -> bool {
    matches!(letter, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
}

/// Writes control, bidi and zero-width characters as `\u{..}`.
fn visible(text: &str, newlines: bool) -> String {
    let mut shown = String::with_capacity(text.len());
    for letter in text.chars() {
        let hidden = is_unsafe_code(letter) || zero_width(letter) || (letter == '\n' && !newlines);
        if hidden {
            shown.extend(letter.escape_unicode());
        } else {
            shown.push(letter);
        }
    }
    shown
}

type OnDecide = Rc<dyn Fn(Decision, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct ApprovalPrompt {
    id: SharedString,
    agent: SharedString,
    ask: Ask,
    worktree: SharedString,
    theme: Theme,
    reason: Option<SharedString>,
    answered: Option<SharedString>,
    on_decide: Option<OnDecide>,
}

impl ApprovalPrompt {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        agent: impl Into<SharedString>,
        ask: Ask,
        worktree: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            agent: agent.into(),
            ask,
            worktree: worktree.into(),
            theme: theme.clone(),
            reason: None,
            answered: None,
            on_decide: None,
        }
    }

    /// In the agent's words.
    pub(crate) fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        self.reason = Some(visible(&reason.into(), true).into());
        self
    }

    /// Takes the place of the buttons and the hatch.
    pub(crate) fn answered(mut self, answer: impl Into<SharedString>) -> Self {
        self.answered = Some(answer.into());
        self
    }

    pub(crate) fn on_decide(
        mut self,
        handler: impl Fn(Decision, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_decide = Some(Rc::new(handler));
        self
    }

    fn buttons(&self) -> impl IntoElement + use<> {
        let buttons = ACTIONS.map(|(decision, name, label, variant)| {
            let id = SharedString::from(format!("{}-{name}", self.id));
            let button = Button::new(id, label, &self.theme).variant(variant);
            match self.on_decide.clone() {
                Some(handler) => button.on_press(decision.control(), move |_, window, cx| {
                    handler(decision, window, cx);
                }),
                None => button,
            }
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(f32::from(space::S8)))
            .children(buttons)
    }
}

impl RenderOnce for ApprovalPrompt {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = |token| paint(&self.theme, Some(token));
        let asking = self.answered.is_none();
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .typeset(text::HEADING)
                    .text_color(colour(Token::InkBright))
                    .child(format!("{} {}", self.agent, self.ask.wants())),
            )
            .child(
                div()
                    .typeset(text::CAPTION)
                    .text_color(colour(Token::InkMuted))
                    .child(format!("in {}", self.worktree)),
            );
        let exact = div()
            .w_full()
            .px(px(f32::from(space::S16)))
            .py(px(f32::from(space::S12)))
            .border_1()
            .border_color(colour(Token::Line))
            .typeset(text::CODE)
            .font_features(FontFeatures::disable_ligatures())
            .text_color(colour(Token::InkBright))
            .child(self.ask.exact());
        let body = div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .p(px(f32::from(space::S16)))
            .child(title)
            .child(exact)
            .children(self.reason.clone().map(|reason| {
                div()
                    .typeset(text::READING)
                    .text_color(colour(Token::Ink))
                    .child(reason)
            }))
            .children(asking.then(|| self.buttons()))
            .children(self.answered.clone().map(|answer| {
                div()
                    .typeset(text::LABEL_STRONG)
                    .text_color(colour(Token::StatusAttention))
                    .child(answer)
            }));
        div()
            // A click answers without moving the keyboard from where the user is typing.
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(f32::from(size::READING)))
            .border_1()
            .border_color(colour(Token::Edge))
            .children(asking.then(|| Hatch::new(&self.theme)))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn what_is_approved_is_shown_whole() {
        let long = format!("cargo test {} \\\n  --nocapture", "-p planner ".repeat(40));
        let cases = [
            (
                Ask::Command(long.clone().into()),
                "wants to run a command",
                long,
            ),
            (
                Ask::Files(vec!["src/a.rs".into(), "src/b.rs".into()]),
                "wants to change files",
                "src/a.rs\nsrc/b.rs".to_owned(),
            ),
            (
                Ask::Command("rm a\u{202e}b\u{200b}c\r\n\techo".into()),
                "wants to run a command",
                "rm a\\u{202e}b\\u{200b}c\\u{d}\n\techo".to_owned(),
            ),
            (
                Ask::Files(vec!["a\nb".into()]),
                "wants to change files",
                "a\\u{a}b".to_owned(),
            ),
        ];

        for (ask, wants, exact) in cases {
            assert_eq!((ask.wants(), ask.exact()), (wants, exact), "{ask:?}");
        }
    }
}
