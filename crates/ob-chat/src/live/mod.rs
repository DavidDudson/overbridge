//! The stream-json of a running `claude -p`, read into [`ChatEvent`]s and written from
//! [`ChatCommand`]s.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

mod queue;

use queue::Queue;

use crate::claude::{Scripts, field, flag, with_parent};
use crate::command::{ChatCommand, PermissionMode, Verdict};
use crate::event::ChatEvent;

const QUESTION_TOOL: &str = "AskUserQuestion";
/// Puts a model or effort pick back on the default.
const DEFAULT: &str = "default";

/// What one line of output means.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub events: Vec<ChatEvent>,
    /// Lines to write back: a refusal of a request this host cannot serve, or what a turn's end releases.
    pub reply: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Refused {
    #[error("no request {0} waits")]
    NotWaiting(String),
    #[error("request {0} runs no command to replace")]
    NoCommand(String),
    #[error("nothing is queued")]
    NothingQueued,
    #[error("too many messages already wait")]
    QueueFull,
}

#[derive(Debug)]
struct Pending {
    tool: String,
    input: Value,
    reason: Option<String>,
}

/// A tool call that waits to be allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    pub request: String,
    pub tool: String,
    pub input: Value,
    /// Why the CLI asks, as a hook that asked worded it.
    pub reason: Option<String>,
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
    scripts: Scripts,
    /// The task of each shell command that runs, by its call.
    commands: BTreeMap<String, String>,
    /// A message was written or the agent spoke, and no result has ended the turn.
    turning: bool,
    queue: Queue,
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
            "system" if field(&value, "subtype") == "compact_boundary" => {
                vec![ChatEvent::Compacted]
            }
            "system" => self.system(&value),
            "conversation_reset" => self.reset(),
            "stream_event" => self.delta(&value),
            "assistant" | "user" | "attachment" => self.message(&value),
            "result" => {
                self.commands.clear();
                // a turn that failed on its own first is still a failure
                self.queue.interrupting &= field(&value, "subtype") == "error_during_execution";
                result(&value)
            }
            _other => Vec::new(),
        };

        self.turned(events)
    }

    /// Follows the turn through `events`; its end releases what waited for it.
    fn turned(&mut self, events: Vec<ChatEvent>) -> Heard {
        self.turning |= events.iter().any(begins_turn);
        if !events
            .iter()
            .any(|event| matches!(event, ChatEvent::TurnEnd { .. }))
        {
            return Heard {
                events,
                reply: None,
            };
        }
        self.turning = false;
        let mut events: Vec<_> = if std::mem::take(&mut self.queue.interrupting) {
            events.into_iter().filter_map(unfailed).collect()
        } else {
            events
        };
        // the next message would fail the same way
        self.queue.held |= events.contains(&ChatEvent::TurnEnd { failed: true });
        let lines = if self.queue.deaf {
            events.extend(self.strand());
            Vec::new()
        } else {
            let mut lines = self.picked();
            if !self.queue.held {
                lines.extend(self.next_message());
            }
            lines
        };

        Heard {
            events,
            reply: (!lines.is_empty()).then(|| lines.join("\n")),
        }
    }

    /// Holds what would have gone at this turn's end, and says so.
    fn strand(&mut self) -> Option<ChatEvent> {
        if self.queue.waiting.is_empty() {
            return None;
        }
        self.queue.held = true;

        Some(ChatEvent::Error {
            text: "the agent is not reading; what is queued was not sent".to_owned(),
        })
    }

    /// Says whether the agent's input takes a line, before the next one is heard.
    pub const fn reading(&mut self, reading: bool) {
        self.queue.deaf = !reading;
    }

    /// Whether `command` writes to the agent at once.
    #[must_use]
    pub const fn writes(&self, command: &ChatCommand) -> bool {
        match command {
            ChatCommand::Send { .. } | ChatCommand::SetModel { .. } => !self.turning,
            ChatCommand::Unqueue => false,
            ChatCommand::SendNow
            | ChatCommand::Interrupt
            | ChatCommand::SetPermissionMode { .. }
            | ChatCommand::PermissionReply { .. }
            | ChatCommand::QuestionReply { .. } => true,
        }
    }

    /// The control lines of the model and effort pick that waits.
    fn picked(&mut self) -> Vec<String> {
        let model = self
            .queue
            .model
            .take()
            .map(|model| self.control(&json!({"subtype": "set_model", "model": model})));
        let effort = self.queue.effort.take().map(|effort| {
            let level = Some(effort).filter(|effort| effort != DEFAULT);
            self.control(
                &json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": level}}),
            )
        });

        model.into_iter().chain(effort).collect()
    }

    /// The oldest queued message as a line, its turn begun.
    fn next_message(&mut self) -> Option<String> {
        let text = self.queue.waiting.pop_front()?;
        self.turning = true;

        Some(user_line(&text))
    }

    /// Whether a turn runs.
    #[must_use]
    pub const fn turning(&self) -> bool {
        self.turning
    }

    /// The messages that wait, oldest first.
    pub fn queued(&self) -> impl Iterator<Item = &str> {
        self.queue.waiting.iter().map(String::as_str)
    }

    /// What waits to be allowed; questions are not listed.
    pub fn permissions(&self) -> impl Iterator<Item = Permission> {
        self.pending
            .iter()
            .filter(|(_, pending)| pending.tool != QUESTION_TOOL)
            .map(|(request, pending)| Permission {
                request: request.clone(),
                tool: pending.tool.clone(),
                input: pending.input.clone(),
                reason: pending.reason.clone(),
            })
    }

    /// The session the agent says it runs.
    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        match &self.session {
            Some(ChatEvent::Session { id, .. }) => Some(id),
            _other => None,
        }
    }

    /// Each running shell command's call and task.
    pub fn commands(&self) -> impl Iterator<Item = (&str, &str)> {
        self.commands
            .iter()
            .map(|(call, task)| (call.as_str(), task.as_str()))
    }

    /// The lines to write for `command`, empty when it only waits, and what it changes.
    ///
    /// # Errors
    /// A reply to a request that does not wait, or of the wrong kind, or nothing queued to act on.
    pub fn command(&mut self, command: ChatCommand) -> Result<(String, Vec<ChatEvent>), Refused> {
        match command {
            ChatCommand::Send { text } => {
                if self.turning && self.queue.waiting.len() >= queue::LIMIT {
                    return Err(Refused::QueueFull);
                }
                self.queue.held = false;
                self.queue.waiting.push_back(text);
                let line = (!self.turning).then(|| self.next_message()).flatten();

                Ok((line.unwrap_or_default(), Vec::new()))
            }
            ChatCommand::SendNow => {
                if self.queue.waiting.is_empty() {
                    return Err(Refused::NothingQueued);
                }
                self.queue.held = false;
                let line = if self.turning {
                    Some(self.interrupt())
                } else {
                    self.next_message()
                };

                Ok((line.unwrap_or_default(), Vec::new()))
            }
            ChatCommand::Unqueue => {
                self.queue
                    .waiting
                    .pop_front()
                    .ok_or(Refused::NothingQueued)?;

                Ok((String::new(), Vec::new()))
            }
            ChatCommand::Interrupt => {
                self.queue.held = true;

                Ok((self.interrupt(), Vec::new()))
            }
            ChatCommand::SetModel { model, effort } => {
                self.queue.model = model.or_else(|| self.queue.model.take());
                self.queue.effort = effort.or_else(|| self.queue.effort.take());
                let lines = if self.turning {
                    Vec::new()
                } else {
                    self.picked()
                };

                Ok((lines.join("\n"), Vec::new()))
            }
            ChatCommand::SetPermissionMode { mode } => Ok((
                self.control(&json!({"subtype": "set_permission_mode", "mode": mode})),
                Vec::new(),
            )),
            ChatCommand::PermissionReply {
                request,
                verdict,
                mode,
                message,
                command: replacement,
            } => {
                let edited = replacement.filter(|_| verdict == Verdict::Allow);
                let replaceable = self.pending.get(&request).is_none_or(|pending| {
                    pending.input.get("command").is_some_and(Value::is_string)
                });
                if edited.is_some() && !replaceable {
                    return Err(Refused::NoCommand(request));
                }
                let mut pending = self.take(&request, false)?;
                if let (Some(edited), Some(fields)) = (edited, pending.input.as_object_mut()) {
                    fields.insert("command".to_owned(), Value::String(edited));
                }
                let response = match verdict {
                    Verdict::Allow => allowed(&pending.input, mode),
                    Verdict::Deny => json!({
                        "behavior": "deny",
                        "message": message.unwrap_or_else(|| "Denied by the user".to_owned()),
                    }),
                };

                Ok(answered(request, &response))
            }
            ChatCommand::QuestionReply {
                request,
                answers,
                response,
            } => {
                let pending = self.take(&request, true)?;
                let mut input = pending.input;
                if let Some(fields) = input.as_object_mut() {
                    fields.insert("answers".to_owned(), json!(answers));
                    fields.extend(response.map(|words| ("response".to_owned(), json!(words))));
                }

                Ok(answered(
                    request,
                    &json!({"behavior": "allow", "updatedInput": input}),
                ))
            }
        }
    }

    /// Whether a permission request or a question waits for a reply.
    #[must_use]
    pub fn waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    fn interrupt(&mut self) -> String {
        self.queue.interrupting = self.turning;

        self.control(&json!({"subtype": "interrupt"}))
    }

    /// Closes what waits: the agent that asked is gone.
    pub fn abandon(&mut self) -> Vec<ChatEvent> {
        self.queue = Queue::default();
        self.turning = false;
        std::mem::take(&mut self.pending)
            .into_keys()
            .map(|request| ChatEvent::RequestClosed { request })
            .collect()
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
        let reason = Some(field(request, "decision_reason"))
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned);
        self.pending.insert(
            id,
            Pending {
                tool,
                input,
                reason,
            },
        );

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

    /// `/clear` began a new conversation, so nothing read so far still ties to it.
    fn reset(&mut self) -> Vec<ChatEvent> {
        self.streaming.clear();
        self.streamed.clear();
        self.scripts = Scripts::default();

        vec![ChatEvent::Cleared]
    }

    fn system(&mut self, value: &Value) -> Vec<ChatEvent> {
        match field(value, "subtype") {
            "task_started" if field(value, "task_type") == "local_bash" => {
                self.commands.insert(
                    field(value, "tool_use_id").to_owned(),
                    field(value, "task_id").to_owned(),
                );
                return Vec::new();
            }
            "task_notification" => {
                let done = field(value, "task_id");
                self.commands.retain(|_, task| task != done);
                return Vec::new();
            }
            _other => {}
        }
        let mode = field(value, "permissionMode");
        let session = match (field(value, "subtype"), &self.session) {
            ("init", _) => ChatEvent::Session {
                id: field(value, "session_id").to_owned(),
                model: field(value, "model").to_owned(),
                mode: mode.to_owned(),
            },
            // a mode change mid-turn is told only here
            ("status", Some(ChatEvent::Session { id, model, .. })) if !mode.is_empty() => {
                ChatEvent::Session {
                    id: id.clone(),
                    model: model.clone(),
                    mode: mode.to_owned(),
                }
            }
            _other => return Vec::new(),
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

    fn message(&mut self, value: &Value) -> Vec<ChatEvent> {
        if flag(value, "isSynthetic") {
            return Vec::new();
        }
        let parent = value["parent_tool_use_id"].as_str();
        let streamed = self.streamed.contains(field(&value["message"], "id"));
        // live lines name it in snake case, the transcript in camel case
        let mut line = value.clone();
        if let Some(fields) = line.as_object_mut()
            && let Some(result) = fields.get("tool_use_result").cloned()
        {
            fields.insert("toolUseResult".to_owned(), result);
        }

        let read = self.scripts.read(&line);
        for event in &read {
            if let ChatEvent::ToolEnd { id, .. } = event {
                self.commands.remove(id);
            }
        }

        read.into_iter()
            .filter(|event| {
                let spoken = matches!(
                    event,
                    ChatEvent::Assistant { .. } | ChatEvent::Thinking { .. }
                );
                let own = matches!(event, ChatEvent::User { .. }) || spoken;

                // a subagent's words stay out, as in the transcript
                !((own && parent.is_some()) || (spoken && streamed))
            })
            .map(|event| match parent {
                Some(_) => with_parent(event, parent),
                None => event,
            })
            .collect()
    }
}

fn allowed(input: &Value, mode: Option<PermissionMode>) -> Value {
    let mut response = json!({"behavior": "allow", "updatedInput": input});
    if let (Some(mode), Some(fields)) = (mode, response.as_object_mut()) {
        fields.insert(
            "updatedPermissions".to_owned(),
            json!([{"type": "setMode", "mode": mode, "destination": "session"}]),
        );
    }

    response
}

/// Whether `event` is said only while a turn runs.
const fn begins_turn(event: &ChatEvent) -> bool {
    matches!(
        event,
        ChatEvent::User { .. }
            | ChatEvent::Assistant { .. }
            | ChatEvent::Thinking { .. }
            | ChatEvent::ToolStart { parent: None, .. }
    )
}

/// An interrupt asked for here is no failure.
fn unfailed(event: ChatEvent) -> Option<ChatEvent> {
    if matches!(event, ChatEvent::Error { .. }) {
        return None;
    }

    Some(if matches!(event, ChatEvent::TurnEnd { .. }) {
        ChatEvent::TurnEnd { failed: false }
    } else {
        event
    })
}

fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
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
    failed
        .then(|| ChatEvent::Error { text: why(value) })
        .into_iter()
        .chain([ChatEvent::TurnEnd { failed }])
        .collect()
}

fn why(value: &Value) -> String {
    let errors = value
        .get("errors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");

    [field(value, "result"), &errors, field(value, "subtype")]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("the turn failed")
        .to_owned()
}

#[cfg(test)]
mod tests;
