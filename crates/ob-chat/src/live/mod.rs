//! The stream-json of a running `claude -p`, read into [`ChatEvent`]s and written from
//! [`ChatCommand`]s.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::claude::{field, flag, line_events, with_parent};
use crate::command::{ChatCommand, Verdict};
use crate::event::ChatEvent;
use crate::patch::changed_lines;

const QUESTION_TOOL: &str = "AskUserQuestion";

/// What one line of output means.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub events: Vec<ChatEvent>,
    /// A line to write back, for a request this host cannot serve.
    pub reply: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Refused {
    #[error("no request {0} waits")]
    NotWaiting(String),
}

#[derive(Debug)]
struct Pending {
    tool: String,
    input: Value,
}

#[derive(Debug, Default)]
pub struct LiveStream {
    pending: BTreeMap<String, Pending>,
    requests: u64,
    /// The message whose deltas arrive now.
    streaming: String,
    /// Messages already reported delta by delta.
    streamed: BTreeSet<String>,
    session: Option<ChatEvent>,
}

impl LiveStream {
    pub fn hear(&mut self, line: &str) -> Heard {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Heard::default();
        };
        let events = match field(&value, "type") {
            "control_request" => return self.requested(&value),
            "control_cancel_request" => self.close(field(&value, "request_id")),
            "control_response" => failed_control(&value),
            "system" => self.system(&value),
            "stream_event" => self.delta(&value),
            "assistant" | "user" => self.message(&value),
            "result" => result(&value),
            _other => Vec::new(),
        };

        Heard {
            events,
            reply: None,
        }
    }

    /// The lines to write for `command`, and what it changes.
    ///
    /// # Errors
    /// A reply to a request that does not wait, or of the wrong kind.
    pub fn command(&mut self, command: ChatCommand) -> Result<(String, Vec<ChatEvent>), Refused> {
        match command {
            ChatCommand::Send { text } => Ok((
                json!({"type": "user", "message": {"role": "user", "content": text}}).to_string(),
                Vec::new(),
            )),
            ChatCommand::Interrupt => {
                Ok((self.control(&json!({"subtype": "interrupt"})), Vec::new()))
            }
            ChatCommand::SetPermissionMode { mode } => Ok((
                self.control(&json!({"subtype": "set_permission_mode", "mode": mode})),
                Vec::new(),
            )),
            ChatCommand::PermissionReply {
                request,
                verdict,
                message,
            } => {
                let pending = self.take(&request, false)?;
                let response = match verdict {
                    Verdict::Allow => json!({"behavior": "allow", "updatedInput": pending.input}),
                    Verdict::Deny => json!({
                        "behavior": "deny",
                        "message": message.unwrap_or_else(|| "Denied by the user".to_owned()),
                    }),
                };

                Ok(answered(request, &response))
            }
            ChatCommand::QuestionReply { request, answers } => {
                let pending = self.take(&request, true)?;
                let mut input = pending.input;
                if let Some(fields) = input.as_object_mut() {
                    fields.insert("answers".to_owned(), json!(answers));
                }

                Ok(answered(
                    request,
                    &json!({"behavior": "allow", "updatedInput": input}),
                ))
            }
        }
    }

    fn take(&mut self, request: &str, question: bool) -> Result<Pending, Refused> {
        let kind_matches = self
            .pending
            .get(request)
            .is_some_and(|pending| (pending.tool == QUESTION_TOOL) == question);

        kind_matches
            .then(|| self.pending.remove(request))
            .flatten()
            .ok_or_else(|| Refused::NotWaiting(request.to_owned()))
    }

    fn control(&mut self, request: &Value) -> String {
        self.requests = self.requests.saturating_add(1);

        json!({
            "type": "control_request",
            "request_id": format!("ob-{}", self.requests),
            "request": request,
        })
        .to_string()
    }

    fn requested(&mut self, value: &Value) -> Heard {
        let id = field(value, "request_id").to_owned();
        let request = value.get("request").unwrap_or(&Value::Null);
        if field(request, "subtype") != "can_use_tool" {
            let reply = json!({
                "type": "control_response",
                "response": {"subtype": "error", "request_id": id, "error": "not supported"},
            });
            return Heard {
                events: Vec::new(),
                reply: Some(reply.to_string()),
            };
        }
        let tool = field(request, "tool_name").to_owned();
        let input = request["input"].clone();
        let event = if tool == QUESTION_TOOL {
            ChatEvent::Question {
                request: id.clone(),
                questions: input.get("questions").cloned().unwrap_or_default(),
            }
        } else {
            ChatEvent::PermissionRequest {
                request: id.clone(),
                tool: tool.clone(),
                input: input.clone(),
            }
        };
        self.pending.insert(id, Pending { tool, input });

        Heard {
            events: vec![event],
            reply: None,
        }
    }

    fn close(&mut self, request: &str) -> Vec<ChatEvent> {
        self.pending
            .remove(request)
            .map(|_| ChatEvent::RequestClosed {
                request: request.to_owned(),
            })
            .into_iter()
            .collect()
    }

    fn system(&mut self, value: &Value) -> Vec<ChatEvent> {
        if field(value, "subtype") != "init" {
            return Vec::new();
        }
        let session = ChatEvent::Session {
            id: field(value, "session_id").to_owned(),
            model: field(value, "model").to_owned(),
            mode: field(value, "permissionMode").to_owned(),
        };
        // `init` repeats every turn
        if self.session.as_ref() == Some(&session) {
            return Vec::new();
        }
        self.session = Some(session.clone());

        vec![session]
    }

    fn delta(&mut self, value: &Value) -> Vec<ChatEvent> {
        if value["parent_tool_use_id"].is_string() {
            return Vec::new();
        }
        let event = &value["event"];
        if field(event, "type") == "message_start" {
            field(&event["message"], "id").clone_into(&mut self.streaming);
            return Vec::new();
        }
        let delta = &event["delta"];
        let id = self.streaming.clone();
        let found = match field(delta, "type") {
            "text_delta" => Some(ChatEvent::Assistant {
                id: id.clone(),
                text: field(delta, "text").to_owned(),
            }),
            "thinking_delta" => Some(ChatEvent::Thinking {
                id: id.clone(),
                text: field(delta, "thinking").to_owned(),
            }),
            _other => None,
        };
        if found.is_some() {
            self.streamed.insert(id);
        }

        found.into_iter().collect()
    }

    fn message(&self, value: &Value) -> Vec<ChatEvent> {
        if flag(value, "isSynthetic") {
            return Vec::new();
        }
        let parent = value["parent_tool_use_id"].as_str();
        let streamed = self.streamed.contains(field(&value["message"], "id"));
        let changed = value
            .get("tool_use_result")
            .and_then(changed_lines)
            .zip(value.pointer("/message/content/0/tool_use_id"))
            .map(|(changed, id)| ChatEvent::Detail {
                id: id.as_str().unwrap_or_default().to_owned(),
                script: None,
                changed: Some(changed),
                millis: None,
            });

        line_events(value)
            .into_iter()
            .filter(|event| {
                let spoken = matches!(
                    event,
                    ChatEvent::Assistant { .. } | ChatEvent::Thinking { .. }
                );
                let own = matches!(event, ChatEvent::User { .. }) || spoken;

                // a subagent's words stay out, as in the transcript
                !((own && parent.is_some()) || (spoken && streamed))
            })
            .map(|event| with_parent(event, parent))
            .chain(changed)
            .collect()
    }
}

fn answered(request: String, response: &Value) -> (String, Vec<ChatEvent>) {
    let line = json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request, "response": response},
    });

    (line.to_string(), vec![ChatEvent::RequestClosed { request }])
}

fn failed_control(value: &Value) -> Vec<ChatEvent> {
    let response = &value["response"];

    (field(response, "subtype") == "error" && field(response, "request_id").starts_with("ob-"))
        .then(|| ChatEvent::Error {
            text: field(response, "error").to_owned(),
        })
        .into_iter()
        .collect()
}

fn result(value: &Value) -> Vec<ChatEvent> {
    let failed = flag(value, "is_error");
    let why = field(value, "result");

    (failed && !why.is_empty())
        .then(|| ChatEvent::Error {
            text: why.to_owned(),
        })
        .into_iter()
        .chain([ChatEvent::TurnEnd { failed }])
        .collect()
}

#[cfg(test)]
mod tests;
