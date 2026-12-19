//! What the agent waits on the user for: a tool permission, `AskUserQuestion` questions, a plan to approve.

use serde_json::Value;

use crate::cards::{ToolCall, field, summary_of};

/// One option of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// What the option is called.
    pub label: String,
    /// What choosing it means; empty when the agent gave none.
    pub description: String,
}

/// One question of an `AskUserQuestion` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The short tag above the question.
    pub header: String,
    /// The question.
    pub text: String,
    /// The options, at least one.
    pub options: Vec<Choice>,
    /// Whether more than one may be picked.
    pub multi: bool,
}

/// What is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// May the tool run on `target`? `denial` is the guard's reason when it refused the call, with its
    /// `overbridge request` hint, so the user sees why inline.
    Permission {
        /// The tool's name.
        tool: String,
        /// What the call acts on.
        target: String,
        /// The guard's refusal, when there was one.
        denial: Option<String>,
    },
    /// The questions of one `AskUserQuestion` call, asked in order.
    Questions(Vec<Question>),
    /// The plan of an `ExitPlanMode` call, as the agent wrote it.
    Plan(String),
}

/// A prompt waiting for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The call that asks.
    pub id: String,
    /// What it asks.
    pub prompt: Prompt,
}

/// What the user answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Run the tool.
    Allow,
    /// Do not run it.
    Deny,
    /// For each question, the indexes of the options picked, ascending.
    Picked(Vec<Vec<usize>>),
    /// Go ahead with the plan.
    Approve,
    /// Do not.
    Reject,
}

/// An answer and the call it belongs to; the shell carries it back to the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The call that asked.
    pub id: String,
    /// The answer.
    pub answer: Answer,
}

fn choice_of(option: &Value) -> Option<Choice> {
    Some(Choice {
        label: field(option, "label")?.to_owned(),
        description: field(option, "description").unwrap_or_default().to_owned(),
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
    /// The prompt an `AskUserQuestion` or `ExitPlanMode` call makes; `None` for any other call, one with
    /// nothing to ask, or one with a malformed question or option (an answer counts positions, so none may be dropped).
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

    /// The permission prompt of `call`, with the guard's refusal when it gave one.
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
