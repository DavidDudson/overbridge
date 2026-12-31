use std::collections::{BTreeMap, BTreeSet};

use ob_chat::ChatEvent;
use serde_json::{Value, json};

use crate::cards::{ToolCall, field, summary_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    /// Empty when the agent gave none.
    pub description: String,
    /// Markdown, or HTML from an agent asked for that.
    pub preview: Option<String>,
}

const SUGGESTED: &str = "(Recommended)";

impl Choice {
    /// The label without the agent's mark of the one it suggests.
    #[must_use]
    pub fn name(&self) -> &str {
        self.label
            .strip_suffix(SUGGESTED)
            .map_or(self.label.as_str(), str::trim_end)
    }

    #[must_use]
    pub fn suggested(&self) -> bool {
        self.label.ends_with(SUGGESTED)
    }

    /// The preview as text to draw: HTML, which nothing here renders, loses its tags. `None` when nothing is left.
    #[must_use]
    pub fn preview_text(&self) -> Option<String> {
        let preview = self.preview.as_deref()?;
        let text = if is_html(preview) {
            untagged(preview)
        } else {
            preview.to_owned()
        };
        let text: String = text
            .chars()
            .filter(|ch| matches!(ch, '\n' | '\t') || !ch.is_control())
            .collect();

        (!text.trim().is_empty()).then(|| text.trim_end().to_owned())
    }
}

/// Tags that end a line.
const BLOCKS: [&str; 9] = ["br", "div", "p", "li", "tr", "pre", "h1", "h2", "h3"];

/// What an HTML preview opens with; a component or other markup is shown as written.
const HTML_STARTS: [&str; 14] = [
    "html", "body", "div", "pre", "p", "table", "ul", "ol", "span", "section", "h1", "h2", "h3",
    "img",
];
const DOCTYPE: &str = "<!doctype html";

fn is_html(preview: &str) -> bool {
    let preview = preview.trim_start();
    if preview
        .get(..DOCTYPE.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(DOCTYPE))
    {
        return true;
    }

    preview
        .strip_prefix('<')
        .and_then(|rest| rest.split(|ch: char| !ch.is_ascii_alphanumeric()).next())
        .is_some_and(|name| HTML_STARTS.contains(&name))
}

/// Where the tag `rest` opens in closes, passing over a `>` in a quoted attribute.
fn tag_end(rest: &str) -> Option<usize> {
    let mut quote = None;
    let mut before = ' ';

    rest.char_indices().find_map(|(at, ch)| {
        match quote {
            Some(open) => quote = (ch != open).then_some(open),
            None if ch == '>' => return Some(at),
            None if before == '=' && matches!(ch, '"' | '\'') => quote = Some(ch),
            None => {}
        }
        if !ch.is_whitespace() {
            before = ch;
        }
        None
    })
}

fn ends_block(tag: &str) -> bool {
    let name = tag
        .trim_start_matches('/')
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default();

    (tag.starts_with('/') || name == "br")
        && BLOCKS.iter().any(|block| name.eq_ignore_ascii_case(block))
}

/// The text between the tags, a line per block, with the common entities read.
fn untagged(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, open)) = rest.split_once('<') {
        text.push_str(before);
        let Some(at) = tag_end(open) else {
            rest = "";
            break;
        };
        let (tag, after) = open.split_at(at);
        if ends_block(tag) {
            text.push('\n');
        }
        rest = after.get(1..).unwrap_or_default();
    }
    text.push_str(rest);

    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub header: String,
    pub text: String,
    /// At least one.
    pub options: Vec<Choice>,
    pub multi: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// `denial` is the guard's reason when it refused the call, with its `overbridge request` hint.
    Permission {
        tool: String,
        target: String,
        denial: Option<String>,
    },
    /// Answered together.
    Questions(Vec<Question>),
    Plan(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub prompt: Prompt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Deny,
    /// By question text.
    Answered(BTreeMap<String, String>),
    /// One reply in words instead of an answer to each question.
    Replied(String),
    Approve,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub id: String,
    pub answer: Answer,
}

impl Reply {
    /// The chat command that answers a question; `None` for a permission or plan answer.
    #[must_use]
    pub fn command(&self) -> Option<Value> {
        let request = &self.id;
        match &self.answer {
            Answer::Answered(answers) => {
                Some(json!({"type": "question-reply", "request": request, "answers": answers}))
            }
            Answer::Replied(words) => {
                Some(json!({"type": "question-reply", "request": request, "response": words}))
            }
            Answer::Allow | Answer::Deny | Answer::Approve | Answer::Reject => None,
        }
    }
}

fn choice_of(option: &Value) -> Option<Choice> {
    Some(Choice {
        label: field(option, "label")?.to_owned(),
        description: field(option, "description").unwrap_or_default().to_owned(),
        preview: field(option, "preview").map(str::to_owned),
    })
}

fn question_of(question: &Value) -> Option<Question> {
    let options: Vec<Choice> = question
        .get("options")?
        .as_array()?
        .iter()
        .map(choice_of)
        .collect::<Option<_>>()?;
    if options.is_empty() {
        return None;
    }

    Some(Question {
        header: field(question, "header").unwrap_or_default().to_owned(),
        text: field(question, "question")?.to_owned(),
        options,
        multi: question
            .get("multiSelect")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

impl Pending {
    /// `None` for any call but `AskUserQuestion` or `ExitPlanMode`, one with nothing to ask, or one with a malformed question or option (an answer counts positions, so none may be dropped).
    #[must_use]
    pub fn from_call(call: &ToolCall) -> Option<Self> {
        let prompt = match call.name.as_str() {
            "AskUserQuestion" => {
                let questions: Vec<Question> = call
                    .input
                    .get("questions")?
                    .as_array()?
                    .iter()
                    .map(question_of)
                    .collect::<Option<_>>()?;
                if questions.is_empty() {
                    return None;
                }
                Prompt::Questions(questions)
            }
            "ExitPlanMode" => Prompt::Plan(field(&call.input, "plan")?.to_owned()),
            _other => return None,
        };

        Some(Self {
            id: call.id.clone(),
            prompt,
        })
    }

    /// The questions `events` asked and have not closed, oldest first, each known by its request.
    #[must_use]
    pub fn waiting_questions(events: &[ChatEvent]) -> Vec<Self> {
        let closed: BTreeSet<&str> = events
            .iter()
            .filter_map(|event| {
                if let ChatEvent::RequestClosed { request } = event {
                    Some(request.as_str())
                } else {
                    None
                }
            })
            .collect();

        events
            .iter()
            .filter_map(|event| {
                let ChatEvent::Question { request, questions } = event else {
                    return None;
                };
                if closed.contains(request.as_str()) {
                    return None;
                }

                Self::from_call(&ToolCall {
                    id: request.clone(),
                    name: "AskUserQuestion".to_owned(),
                    input: json!({ "questions": questions }),
                    response: None,
                    failed: false,
                })
            })
            .collect()
    }

    #[must_use]
    pub fn permission(call: &ToolCall, denial: Option<&str>) -> Self {
        Self {
            id: call.id.clone(),
            prompt: Prompt::Permission {
                tool: call.name.clone(),
                target: summary_of(&call.input),
                denial: denial.map(str::to_owned),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "c1".to_owned(),
            name: name.to_owned(),
            input,
            response: None,
            failed: false,
        }
    }

    #[test]
    fn ask_user_question_reads_every_question_with_its_options() {
        let ask = call(
            "AskUserQuestion",
            json!({ "questions": [
                { "header": "Lib", "question": "Which?", "multiSelect": true,
                  "options": [{ "label": "a", "description": "first" }, { "label": "b" }] },
                { "question": "Second", "options": [{ "label": "x" }], "header": 3 }
            ] }),
        );
        let got = Pending::from_call(&ask);

        let choice = |label: &str, description: &str| Choice {
            label: label.to_owned(),
            description: description.to_owned(),
            preview: None,
        };
        assert_eq!(
            got,
            Some(Pending {
                id: "c1".to_owned(),
                prompt: Prompt::Questions(vec![
                    Question {
                        header: "Lib".to_owned(),
                        text: "Which?".to_owned(),
                        options: vec![choice("a", "first"), choice("b", "")],
                        multi: true,
                    },
                    Question {
                        header: String::new(),
                        text: "Second".to_owned(),
                        options: vec![choice("x", "")],
                        multi: false,
                    },
                ]),
            })
        );
    }

    #[test]
    fn waiting_questions_drop_the_closed_and_a_reply_names_its_request() {
        let asked = |request: &str| ChatEvent::Question {
            request: request.to_owned(),
            questions: json!([{ "question": "Go?", "options": [{ "label": "y" }] }]),
        };
        let events = [
            asked("r1"),
            asked("r2"),
            ChatEvent::RequestClosed {
                request: "r1".to_owned(),
            },
        ];

        let ids: Vec<String> = Pending::waiting_questions(&events)
            .into_iter()
            .map(|pending| pending.id)
            .collect();
        assert_eq!(ids, ["r2"]);
        let reply = Reply {
            id: "r2".to_owned(),
            answer: Answer::Replied("no".to_owned()),
        };
        assert_eq!(
            reply.command(),
            Some(json!({"type": "question-reply", "request": "r2", "response": "no"}))
        );
    }

    #[rstest::rstest]
    #[case::markdown("```\n+--+\n```", Some("```\n+--+\n```"))]
    #[case::html(
        "<div style=\"a:b\"><h1>Top</h1><p>a &lt; b</p></div>",
        Some("Top\na < b")
    )]
    #[case::component(
        "<Button kind=\"a\">Go</Button>",
        Some("<Button kind=\"a\">Go</Button>")
    )]
    #[case::document("<!DOCTYPE html><html><body><p>A</p></body></html>", Some("A"))]
    #[case::quoted_bracket("<div title=\"a > b\">A</div>", Some("A"))]
    #[case::picture_only("<div><img src=\"a.png\"></div>", None)]
    fn a_preview_is_drawn_as_text(#[case] preview: &str, #[case] want: Option<&str>) {
        let choice = Choice {
            label: "a".to_owned(),
            description: String::new(),
            preview: Some(preview.to_owned()),
        };

        assert_eq!(choice.preview_text().as_deref(), want);
    }

    #[test]
    fn a_plan_and_a_permission_name_what_they_ask_and_other_calls_ask_nothing() {
        let plan = Pending::from_call(&call("ExitPlanMode", json!({ "plan": "1. do it" })));
        let bash = call("Bash", json!({ "command": "rm x\nmore" }));
        let perm = Pending::permission(&bash, Some("guard: use overbridge request"));

        assert_eq!(
            plan.map(|pending| pending.prompt),
            Some(Prompt::Plan("1. do it".to_owned()))
        );
        assert_eq!(
            perm.prompt,
            Prompt::Permission {
                tool: "Bash".to_owned(),
                target: "rm x".to_owned(),
                denial: Some("guard: use overbridge request".to_owned()),
            }
        );
        let broken = |questions: Value| {
            Pending::from_call(&call("AskUserQuestion", json!({ "questions": questions })))
        };
        assert_eq!(broken(json!([{ "question": "q", "options": [] }])), None);
        assert_eq!(
            broken(json!([
                { "question": "ok", "options": [{ "label": "a" }] },
                { "question": "bad", "options": [{ "description": "no label" }] }
            ])),
            None
        );
        assert_eq!(Pending::from_call(&bash), None);
        assert_eq!(
            Pending::from_call(&call("AskUserQuestion", json!({}))),
            None
        );
    }
}
