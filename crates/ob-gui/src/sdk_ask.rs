//! The questions an SDK view's agent waits on, under its thread. `PromptPane` holds what has been picked.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, div, px, relative, rgb,
};
use gpui_component::input::{InputEvent, InputState};
use ob_gui_api::control_ids::{
    SDK_ASK_FILL, SDK_ASK_PICK, SDK_ASK_REST, SDK_ASK_SEND, SDK_ASK_WORDS,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_chat::{Form, PromptPane, Question};

use super::Shell;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::text_field::TextField;
use crate::fonts::Typeset as _;
use crate::orchestrator_thread::clean;

/// The text fields of one ask.
pub(super) struct Fields {
    pub(super) id: String,
    /// One per question.
    own: Vec<Entity<InputState>>,
    words: Entity<InputState>,
    _changes: Vec<Subscription>,
}

impl Fields {
    pub(super) fn new(
        ws: &str,
        id: String,
        questions: usize,
        window: &mut Window,
        cx: &mut Context<'_, Shell>,
    ) -> Self {
        let mut field =
            |hint: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let own: Vec<_> = (0..questions).map(|_| field("Your own words")).collect();
        let words = field("Or reply in words to all of it");
        let mut changes: Vec<_> = own
            .iter()
            .enumerate()
            .map(|(question, state)| {
                let ws = ws.to_owned();
                cx.subscribe(state, move |shell, state, event: &InputEvent, cx| {
                    typed_own(shell, (&ws, question), &state, event, cx);
                })
            })
            .collect();
        let of = ws.to_owned();
        changes.push(
            cx.subscribe(&words, move |shell, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let typed = state.read(cx).value().to_string();
                    super::answer(shell, &of, |ask| ask.reply_in_words(&typed), cx);
                }
            }),
        );

        Self {
            id,
            own,
            words,
            _changes: changes,
        }
    }

    #[cfg(test)]
    pub(super) fn text(&self, question: usize, cx: &gpui::App) -> Option<String> {
        self.own
            .get(question)
            .map(|field| field.read(cx).value().to_string())
    }

    /// A pick replaces a pick-one question's own words, so the field follows the form.
    pub(super) fn show(&self, form: &Form, window: &mut Window, cx: &mut Context<'_, Shell>) {
        for (question, state) in self.own.iter().enumerate() {
            let own = form.own(question).to_owned();
            if state.read(cx).value().trim() != own {
                state.update(cx, |field, cx| field.set_value(own, window, cx));
            }
        }
    }
}

fn typed_own(
    shell: &mut Shell,
    (ws, question): (&str, usize),
    state: &Entity<InputState>,
    event: &InputEvent,
    cx: &mut Context<'_, Shell>,
) {
    if matches!(event, InputEvent::Change) {
        let typed = state.read(cx).value().to_string();
        shell.sdk.asked(ws, |ask| ask.write(question, &typed));
        cx.notify();
    }
}

/// What every row needs to draw itself and to report a press.
struct Drawn<'a> {
    ws: &'a str,
    form: &'a Form,
    current: Option<usize>,
    theme: &'a Theme,
    shell: &'a WeakEntity<Shell>,
}

impl Drawn<'_> {
    fn colour(&self, token: Token) -> gpui::Rgba {
        rgb(self.theme.color(token).hex())
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        press: ob_gui_api::control_ids::ControlId,
        act: impl Fn(&mut PromptPane) + 'static,
    ) -> Button {
        let (shell, ws) = (self.shell.clone(), self.ws.to_owned());

        Button::new(id, label, self.theme).on_press(press, move |_, _, cx| {
            let _gone = shell.update(cx, |shell, cx| super::answer(shell, &ws, &act, cx));
        })
    }

    fn option(&self, question: usize, asked: &Question, option: usize) -> AnyElement {
        let Some(choice) = asked.options.get(option) else {
            return div().into_any_element();
        };
        let mark = match (asked.multi, self.form.picked(question, option)) {
            (true, true) => "[x]",
            (true, false) => "[ ]",
            (false, true) => "(*)",
            (false, false) => "( )",
        };
        let (shell, ws) = (self.shell.clone(), self.ws.to_owned());
        let preview = choice.preview_text().map(|words| {
            div()
                .debug_selector(move || format!("sdk-ask-preview-{question}-{option}"))
                .font_family("monospace")
                .typeset(text::CODE)
                .p(px(f32::from(space::S8)))
                .border_1()
                .border_color(self.colour(Token::Edge))
                .rounded(px(f32::from(radius::CONTROL)))
                .text_color(self.colour(Token::Ink))
                .children(words.lines().map(|line| div().child(line.to_owned())))
        });

        div()
            .id((
                "sdk-ask-option",
                question.saturating_mul(100).saturating_add(option),
            ))
            .debug_selector(move || format!("sdk-ask-option-{question}-{option}"))
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .flex_none()
                    .text_color(self.colour(Token::InkBright))
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap(px(f32::from(space::S8)))
                            .child(
                                div()
                                    .text_color(self.colour(Token::Ink))
                                    .child(clean(choice.name())),
                            )
                            .children(choice.suggested().then(|| {
                                div()
                                    .text_color(self.colour(Token::InkBright))
                                    .child("Claude would pick this")
                            })),
                    )
                    .children((!choice.description.is_empty()).then(|| {
                        div()
                            .text_color(self.colour(Token::InkMuted))
                            .child(clean(&choice.description))
                    }))
                    .children(preview),
            )
            .clickable(self.theme)
            .on_press(SDK_ASK_PICK, move |_, _, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.sdk.asked(&ws, |ask| ask.pick(question, option));
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn question(
        &self,
        index: usize,
        asked: &Question,
        own: Option<&Entity<InputState>>,
    ) -> AnyElement {
        let head = if self.current == Some(index) {
            Token::StatusAttention
        } else {
            Token::InkBright
        };

        div()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .text_color(self.colour(head))
                    .child(format!("? {}", clean(&asked.text))),
            )
            .children((0..asked.options.len()).map(|option| self.option(index, asked, option)))
            .children(own.map(|state| TextField::new(state, "", self.theme).bare()))
            .into_any_element()
    }
}

pub(super) fn render(
    ws: &str,
    ask: &PromptPane,
    fields: Option<&Fields>,
    theme: &Theme,
    shell: &WeakEntity<Shell>,
) -> Option<AnyElement> {
    let form = ask.form()?;
    let drawn = Drawn {
        ws,
        form: &form,
        current: ask.current(),
        theme,
        shell,
    };
    let fields = fields.filter(|fields| ask.front() == Some(fields.id.as_str()));
    let questions = form.questions().iter().enumerate().map(|(index, asked)| {
        drawn.question(
            index,
            asked,
            fields.and_then(|fields| fields.own.get(index)),
        )
    });
    let words = fields.map(|fields| {
        let state = fields.words.clone();
        let (shell, of) = (shell.clone(), ws.to_owned());
        let reply = Button::new("sdk-ask-words", "Reply in words", theme).on_press(
            SDK_ASK_WORDS,
            move |_, _, cx| {
                let typed = state.read(cx).value().to_string();
                let _gone = shell.update(cx, |shell, cx| {
                    super::answer(shell, &of, |ask| ask.reply_in_words(&typed), cx);
                });
            },
        );

        div()
            .flex()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .flex_1()
                    .child(TextField::new(&fields.words, "", theme).bare()),
            )
            .child(reply)
    });
    let send = drawn
        .button("sdk-ask-send", "Send", SDK_ASK_SEND, PromptPane::send)
        .variant(Variant::Primary)
        .disabled(form.answers().is_none());
    let buttons = div()
        .flex()
        .gap(px(f32::from(space::S8)))
        .child(drawn.button(
            "sdk-ask-fill",
            "Fill in Claude's picks",
            SDK_ASK_FILL,
            PromptPane::fill,
        ))
        .child(drawn.button(
            "sdk-ask-rest",
            "Send, leave the rest to Claude",
            SDK_ASK_REST,
            PromptPane::send_leaving_rest,
        ))
        .child(send);

    Some(
        div()
            .id("sdk-ask")
            .debug_selector(|| "sdk-ask".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .max_h(relative(0.7))
            .overflow_y_scroll()
            .p(px(f32::from(space::S12)))
            .gap(px(f32::from(space::S12)))
            .typeset(text::READING)
            .children(questions)
            .child(buttons)
            .children(words)
            .into_any_element(),
    )
}
