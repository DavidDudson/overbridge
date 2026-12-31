use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, WeakEntity, Window, div, px, rgb,
};
use ob_gui_api::control_ids::ORCHESTRATOR_ANSWER;
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_chat::{Block, Pending, Prompt, Question, ToolCall};
use serde_json::Value;

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::fonts::Typeset as _;
use crate::orchestrator_thread::clean;
use crate::shell::Shell;

const TOOL: &str = "AskUserQuestion";
const OTHER: &str = "Other answer";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) id: String,
    pub(crate) questions: Vec<Question>,
    previewed: bool,
}

impl Asked {
    pub(crate) fn pending(blocks: &[Block]) -> Option<Self> {
        let Some(Block::Tool(tool)) = blocks.last() else {
            return None;
        };
        if tool.name != TOOL || tool.output.is_some() {
            return None;
        }
        let input: Value = serde_json::from_str(&tool.input).ok()?;
        let previewed = input
            .get("questions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|question| question.get("options").and_then(Value::as_array))
            .flatten()
            .any(|option| {
                option
                    .get("preview")
                    .is_some_and(|preview| !preview.is_null())
            });
        let call = ToolCall {
            id: tool.id.clone(),
            name: tool.name.clone(),
            input,
            response: None,
            failed: false,
        };
        let Prompt::Questions(questions) = Pending::from_call(&call)?.prompt else {
            return None;
        };

        Some(Self {
            id: call.id,
            questions,
            previewed,
        })
    }

    pub(crate) const fn numbers(&self) -> Option<usize> {
        match self.questions.as_slice() {
            [only] if !only.multi && !self.previewed => Some(only.options.len().saturating_add(1)),
            _ => None,
        }
    }

    pub(crate) fn render(
        &self,
        sent: bool,
        theme: &Theme,
        shell: &WeakEntity<Shell>,
    ) -> AnyElement {
        let colour = |token| rgb(theme.color(token).hex());
        let choosable = self.numbers().is_some() && !sent;
        let row = |number: usize, label: &str, description: &str| {
            let line = div()
                .id(("orchestrator-choice", number))
                .debug_selector(move || format!("orchestrator-choice-{number}"))
                .flex()
                .gap(px(f32::from(space::S8)))
                .child(
                    div()
                        .flex_none()
                        .text_color(colour(Token::InkBright))
                        .child(number.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(colour(Token::Ink)).child(clean(label)))
                        .child(
                            div()
                                .text_color(colour(Token::InkMuted))
                                .child(clean(description)),
                        ),
                );
            if !choosable {
                return line.into_any_element();
            }
            line.clickable(theme)
                .on_press(ORCHESTRATOR_ANSWER, press(shell.clone(), number))
                .into_any_element()
        };
        let hint = match (self.numbers(), sent) {
            (Some(_), false) => None,
            (Some(_), true) => Some("Sent"),
            (None, _) => Some("Answer in the terminal"),
        };
        let questions = self.questions.iter().map(|question| {
            let other = self.numbers().map(|last| row(last, OTHER, ""));

            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_color(colour(Token::StatusAttention))
                        .child(format!("? {}", clean(&question.text))),
                )
                .children(question.options.iter().enumerate().map(|(index, option)| {
                    row(index.saturating_add(1), &option.label, &option.description)
                }))
                .children(other)
        });

        div()
            .debug_selector(|| "orchestrator-question".to_owned())
            .flex()
            .flex_col()
            .flex_none()
            .px(px(f32::from(space::S12)))
            .gap(px(f32::from(space::S8)))
            .typeset(text::READING)
            .children(questions)
            .children(hint.map(|words| div().text_color(colour(Token::InkMuted)).child(words)))
            .into_any_element()
    }
}

fn press(
    shell: WeakEntity<Shell>,
    number: usize,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        let _gone = shell.update(cx, |shell, cx| shell.answer_question(number, window, cx));
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_chat::Tool;
    use pretty_assertions::assert_eq;

    use super::*;

    const ONE: &str =
        r#"{"questions":[{"question":"Go?","options":[{"label":"Yes"},{"label":"No"}]}]}"#;
    const PREVIEWED: &str =
        r#"{"questions":[{"question":"Go?","options":[{"label":"Yes","preview":"x"}]}]}"#;
    const MANY: &str =
        r#"{"questions":[{"question":"Which?","multiSelect":true,"options":[{"label":"a"}]}]}"#;
    const TWO: &str = r#"{"questions":[{"question":"A?","options":[{"label":"a"}]},{"question":"B?","options":[{"label":"b"}]}]}"#;

    fn call(name: &str, input: &str, output: Option<&str>) -> Block {
        Block::Tool(Box::new(Tool {
            id: "t1".to_owned(),
            name: name.to_owned(),
            input: input.to_owned(),
            reason: "".into(),
            line: None,
            output: output.map(str::to_owned),
            failed: false,
            script: None,
            changed: None,
            millis: None,
            children: Vec::new(),
        }))
    }

    #[test]
    fn only_the_last_unanswered_question_is_pending() {
        let cases = [
            (vec![call(TOOL, ONE, None)], Some(Some(3))),
            (vec![call(TOOL, MANY, None)], Some(None)),
            (vec![call(TOOL, TWO, None)], Some(None)),
            (vec![call(TOOL, PREVIEWED, None)], Some(None)),
            (vec![call(TOOL, ONE, Some("Yes"))], None),
            (
                vec![
                    call(TOOL, ONE, None),
                    Block::User {
                        text: "no".to_owned(),
                    },
                ],
                None,
            ),
            (vec![call("ExitPlanMode", r#"{"plan":"p"}"#, None)], None),
            (vec![call(TOOL, "Go?", None)], None),
        ];

        for (blocks, want) in cases {
            let got = Asked::pending(&blocks).map(|asked| asked.numbers());

            assert_eq!(got, want, "{blocks:?}");
        }
    }
}
