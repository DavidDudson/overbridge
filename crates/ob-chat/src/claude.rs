use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::event::ChatEvent;
use crate::patch::{changed_lines, first_changed};

const HIDDEN: [&str; 4] = [
    "isMeta",
    "isSidechain",
    "isCompactSummary",
    "isVisibleInTranscriptOnly",
];

const WRAPPERS: [&str; 10] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<bash-input>",
    "<bash-stdout>",
    "<system-reminder>",
    "<task-notification>",
];

#[must_use]
pub fn claude_events(jsonl: &str) -> Vec<ChatEvent> {
    jsonl
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| !HIDDEN.iter().any(|key| flag(line, key)))
        .scan(Scripts::default(), |scripts, line| {
            Some(scripts.read(&line))
        })
        .flatten()
        .collect()
}

/// Ties a `REPL` script's calls to the `REPL` call: Claude Code writes them, unnamed, after the line
/// that delivers the script's end.
#[derive(Debug, Default)]
pub(crate) struct Scripts {
    repls: BTreeSet<String>,
    polls: BTreeSet<String>,
    evals: BTreeMap<u64, String>,
    /// Scripts whose end has been given to their call.
    ended: BTreeSet<u64>,
    /// Since the agent last spoke. `None` is a script whose call is not in the transcript.
    delivered: BTreeSet<Option<String>>,
    /// Calls were read since the last delivery, so the next one starts afresh.
    spent: bool,
}

impl Scripts {
    pub(crate) fn read(&mut self, line: &Value) -> Vec<ChatEvent> {
        let mut events = line_events(line);
        events.extend(edited(line));
        if flag(line, "isVirtual") {
            self.spent = true;
            let owner = self.owner();
            return events
                .into_iter()
                .map(|event| with_parent(event, owner))
                .collect();
        }
        match field(line, "type") {
            "assistant" => self.called(line),
            "user" => events = self.answered(line, events),
            "attachment" => events.extend(self.attached(line)),
            _other => {}
        }

        events
    }

    /// Scripts delivered together leave their calls unattributable.
    fn owner(&self) -> Option<&str> {
        match (self.delivered.len(), self.delivered.first()) {
            (1, Some(owner)) => owner.as_deref(),
            _other => None,
        }
    }

    fn called(&mut self, line: &Value) {
        self.delivered.clear();
        for block in blocks(line) {
            let ids = match field(block, "name") {
                "REPL" => &mut self.repls,
                "Poll" => &mut self.polls,
                _other => continue,
            };
            ids.insert(field(block, "id").to_owned());
        }
    }

    /// A `REPL` receipt ends nothing, and a `Poll` result loses the ends shown under their own calls.
    fn answered(&mut self, line: &Value, mut events: Vec<ChatEvent>) -> Vec<ChatEvent> {
        for block in blocks(line) {
            let id = field(block, "tool_use_id");
            if self.polls.contains(id) {
                let text = block.get("content").map_or_default(result_text);
                let rest = self.without_ends(&text);
                replace_output(&mut events, id, &rest);
                events.extend(self.report(&text));
            } else if self.repls.contains(id)
                && let Some(interrupted) = self.returned(line, id)
            {
                events.retain(
                    |event| !matches!(event, ChatEvent::ToolEnd { id: own, .. } if own == id),
                );
                events.extend(interrupted);
            }
        }

        events
    }

    /// An asynchronous call returns a receipt (`Some`), a synchronous one its script's result.
    fn returned(&mut self, line: &Value, id: &str) -> Option<Vec<ChatEvent>> {
        let receipt = line
            .get("toolUseResult")
            .filter(|result| flag(result, "asyncDispatched"))
            .and_then(|result| result.get("evalId")?.as_u64());
        let Some(eval) = receipt else {
            self.deliver([Some(id.to_owned())]);
            return None;
        };
        let interrupted = if self.evals.contains_key(&eval) {
            self.restarted()
        } else {
            Vec::new()
        };
        self.evals.insert(eval, id.to_owned());

        Some(interrupted)
    }

    /// A number given out again means the script runner restarted, so what still ran is gone.
    fn restarted(&mut self) -> Vec<ChatEvent> {
        let ended = std::mem::take(&mut self.ended);

        std::mem::take(&mut self.evals)
            .into_iter()
            .filter(|(eval, _)| !ended.contains(eval))
            .map(|(_, id)| ChatEvent::ToolEnd {
                id,
                output: "Interrupted".to_owned(),
                failed: true,
            })
            .collect()
    }

    fn attached(&mut self, line: &Value) -> Vec<ChatEvent> {
        let envelopes = line
            .pointer("/attachment/envelopes")
            .and_then(Value::as_array);

        envelopes
            .into_iter()
            .flatten()
            .flat_map(|envelope| self.report(envelope.as_str().unwrap_or_default()))
            .collect()
    }

    /// Ends the calls of the scripts `text` reports.
    fn report(&mut self, text: &str) -> Vec<ChatEvent> {
        let found: Vec<_> = ended(text).collect();
        let owners: Vec<_> = found
            .iter()
            .map(|end| self.evals.get(&end.eval).cloned())
            .collect();
        self.deliver(owners);

        found
            .into_iter()
            .filter_map(|end| {
                let id = self.evals.get(&end.eval)?.clone();
                self.ended.insert(end.eval).then_some((id, end))
            })
            .flat_map(|(id, end)| {
                [
                    ChatEvent::ToolEnd {
                        id: id.clone(),
                        output: end.output,
                        failed: end.failed,
                    },
                    ChatEvent::Detail {
                        id,
                        script: None,
                        changed: None,
                        line: None,
                        millis: end.millis,
                    },
                ]
            })
            .collect()
    }

    fn without_ends(&self, text: &str) -> String {
        let mut cut = false;
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| {
                cut &= !line.starts_with("<event ");
                cut |= end_header(line).is_some_and(|end| {
                    self.evals.contains_key(&end.eval) && !self.ended.contains(&end.eval)
                });
                let keep = !cut;
                cut &= *line != "</event>";

                keep
            })
            .collect();

        kept.join("\n")
    }

    fn deliver(&mut self, owners: impl IntoIterator<Item = Option<String>>) {
        let mut owners = owners.into_iter().peekable();
        if self.spent && owners.peek().is_some() {
            self.delivered.clear();
            self.spent = false;
        }
        self.delivered.extend(owners);
    }
}

fn replace_output(events: &mut [ChatEvent], id: &str, rest: &str) {
    for event in events {
        if let ChatEvent::ToolEnd {
            id: own, output, ..
        } = event
            && own == id
        {
            rest.clone_into(output);
        }
    }
}

struct End {
    eval: u64,
    millis: Option<u64>,
    output: String,
    failed: bool,
}

fn attribute<T: std::str::FromStr>(line: &str, name: &str) -> Option<T> {
    let (_, rest) = line.split_once(&format!(r#" {name}=""#))?;

    rest.split('"').next()?.parse().ok()
}

fn end_header(line: &str) -> Option<End> {
    let header = line.starts_with("<event ") && line.contains(r#" kind="repl-eval" "#);

    header.then(|| {
        Some(End {
            eval: attribute(line, "eval")?,
            millis: attribute(line, "ms"),
            output: String::new(),
            failed: false,
        })
    })?
}

/// The scripts whose end `text` reports. A script's own output is escaped, so it cannot forge one.
fn ended(text: &str) -> impl Iterator<Item = End> {
    let mut lines = text.lines().peekable();

    std::iter::from_fn(move || {
        let mut end = lines.by_ref().find_map(end_header)?;
        // An event cut short stops at the next one.
        let mut body: Vec<&str> =
            std::iter::from_fn(|| lines.next_if(|line| !line.starts_with("<event ")))
                .take_while(|line| *line != "</event>")
                .collect();
        let error = body.iter().position(|line| line.starts_with("<error>"));
        end.failed = error.is_some();
        // The error leads, ahead of what the script logged.
        body.rotate_left(error.unwrap_or_default());
        end.output = plain(&body);

        Some(end)
    })
}

/// The event's body without its tags and escapes.
fn plain(body: &[&str]) -> String {
    const TAGS: [&str; 6] = [
        "<log>",
        "</log>",
        "<result>",
        "</result>",
        "<error>",
        "</error>",
    ];
    let text = TAGS
        .iter()
        .fold(body.join("\n"), |text, tag| text.replace(tag, ""));

    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_owned()
}

fn edited(line: &Value) -> Option<ChatEvent> {
    let changed = changed_lines(line.get("toolUseResult")?)?;
    let block = blocks(line).find(|block| field(block, "type") == "tool_result")?;

    Some(ChatEvent::Detail {
        id: field(block, "tool_use_id").to_owned(),
        script: None,
        changed: Some(changed),
        line: line.get("toolUseResult").and_then(first_changed),
        millis: None,
    })
}

pub(crate) fn with_parent(mut event: ChatEvent, owner: Option<&str>) -> ChatEvent {
    if let ChatEvent::ToolStart { parent, .. } = &mut event {
        *parent = owner.map(str::to_owned);
    }

    event
}

fn blocks(line: &Value) -> impl Iterator<Item = &Value> {
    line.pointer("/message/content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub(crate) fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

pub(crate) fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn line_events(line: &Value) -> Vec<ChatEvent> {
    let kind = field(line, "type");
    if kind == "attachment" {
        return line
            .get("attachment")
            .and_then(queued)
            .into_iter()
            .collect();
    }
    let Some(message) = line.get("message") else {
        return Vec::new();
    };
    let content = message.get("content");
    if kind == "user"
        && let Some(text) = content.and_then(Value::as_str)
    {
        return said(text).into_iter().collect();
    }
    match kind {
        "user" => blocks(line).filter_map(user_block).collect(),
        "assistant" => {
            let id = field(message, "id");
            blocks(line)
                .flat_map(|block| agent_block(id, block).into_iter().chain(script_of(block)))
                .collect()
        }
        _other => Vec::new(),
    }
}

fn said(text: &str) -> Option<ChatEvent> {
    let text = text.trim();

    let markup = WRAPPERS.iter().any(|tag| text.starts_with(tag));

    (!text.is_empty() && !markup).then(|| ChatEvent::User {
        text: text.to_owned(),
    })
}

fn queued(attachment: &Value) -> Option<ChatEvent> {
    let typed = attachment
        .get("origin")
        .is_none_or(|origin| field(origin, "kind") == "human");
    let prompt = field(attachment, "type") == "queued_command"
        && field(attachment, "commandMode") == "prompt";

    (typed && prompt)
        .then(|| said(field(attachment, "prompt")))
        .flatten()
}

fn user_block(block: &Value) -> Option<ChatEvent> {
    match field(block, "type") {
        "text" => said(field(block, "text")),
        "tool_result" => Some(ChatEvent::ToolEnd {
            id: field(block, "tool_use_id").to_owned(),
            output: block.get("content").map_or_default(result_text),
            failed: flag(block, "is_error"),
        }),
        _other => None,
    }
}

fn agent_block(id: &str, block: &Value) -> Option<ChatEvent> {
    match field(block, "type") {
        "text" => Some(ChatEvent::Assistant {
            id: id.to_owned(),
            text: field(block, "text").to_owned(),
        }),
        "tool_use" => Some(ChatEvent::ToolStart {
            id: field(block, "id").to_owned(),
            parent: None,
            name: field(block, "name").to_owned(),
            input: match field(block, "name") {
                // Its row never shows the code as its reason.
                "REPL" => block
                    .get("input")
                    .map_or_default(|input| field(input, "description").to_owned()),
                _other => block.get("input").map_or_default(argument),
            },
            // a `REPL` call's description is its input
            reason: match field(block, "name") {
                "REPL" => String::new(),
                _other => block
                    .get("input")
                    .map_or_default(|input| field(input, "description").to_owned()),
            },
        }),
        _other => None,
    }
}

fn script_of(block: &Value) -> Option<ChatEvent> {
    (field(block, "type") == "tool_use" && field(block, "name") == "REPL").then(|| {
        ChatEvent::Detail {
            id: field(block, "id").to_owned(),
            script: block
                .get("input")
                .map(|input| field(input, "code").to_owned()),
            changed: None,
            line: None,
            millis: None,
        }
    })
}

fn result_text(content: &Value) -> String {
    content.as_str().map_or_else(
        || {
            content
                .as_array()
                .into_iter()
                .flatten()
                .map(|block| field(block, "text"))
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        },
        str::to_owned,
    )
}

fn argument(input: &Value) -> String {
    [
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "description",
    ]
    .into_iter()
    .map(|key| field(input, key))
    .find(|text| !text.is_empty())
    .map_or_else(|| input.to_string(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn user(text: &str) -> ChatEvent {
        ChatEvent::User {
            text: text.to_owned(),
        }
    }

    #[rstest]
    #[case::typed(r#"{"type":"user","message":{"content":"hi"}}"#, vec![user("hi")])]
    #[case::text_block(r#"{"type":"user","message":{"content":[{"type":"text","text":"hi"}]}}"#, vec![user("hi")])]
    #[case::reply(
        r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"ok"}]}}"#,
        vec![ChatEvent::Assistant { id: "m1".to_owned(), text: "ok".to_owned() }]
    )]
    #[case::call(
        r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls","description":"List"}}]}}"#,
        vec![ChatEvent::ToolStart { id: "t1".to_owned(), parent: None, name: "Bash".to_owned(), input: "ls".to_owned(), reason: "List".to_owned() }]
    )]
    #[case::notebook(
        r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"NotebookEdit","input":{"notebook_path":"/w/n.ipynb","new_source":"x"}}]}}"#,
        vec![ChatEvent::ToolStart { id: "t1".to_owned(), parent: None, name: "NotebookEdit".to_owned(), input: "/w/n.ipynb".to_owned(), reason: String::new() }]
    )]
    #[case::failed_result(
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]}]}}"#,
        vec![ChatEvent::ToolEnd { id: "t1".to_owned(), output: "a\nb".to_owned(), failed: true }]
    )]
    #[case::cli_markup(r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#, vec![])]
    #[case::meta(r#"{"type":"user","isMeta":true,"message":{"content":"hi"}}"#, vec![])]
    #[case::subagent(r#"{"type":"user","isSidechain":true,"message":{"content":"hi"}}"#, vec![])]
    #[case::other_type(r#"{"type":"api-request-blob","message":{"content":"hi"}}"#, vec![])]
    #[case::typed_markup(r#"{"type":"user","message":{"content":"<div> is off"}}"#, vec![user("<div> is off")])]
    #[case::compact_summary(r#"{"type":"user","isCompactSummary":true,"message":{"content":"hi"}}"#, vec![])]
    #[case::queued(r#"{"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"hi"}}"#, vec![user("hi")])]
    #[case::queued_by_a_peer(r#"{"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"hi","origin":{"kind":"peer"}}}"#, vec![])]
    #[case::half_written(r#"{"type":"user","mess"#, vec![])]
    fn a_line_reads_as_its_events(#[case] line: &str, #[case] want: Vec<ChatEvent>) {
        assert_eq!(claude_events(line), want);
    }

    fn call(id: &str, name: &str) -> String {
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":id,"name":name}]}})
            .to_string()
    }

    fn result(id: &str, content: &str, receipt: Option<u64>) -> String {
        let result = receipt.map(|eval| json!({"asyncDispatched":true,"evalId":eval}));
        json!({"type":"user","toolUseResult":result,"message":{"content":[
            {"type":"tool_result","tool_use_id":id,"content":content}
        ]}})
        .to_string()
    }

    fn end_of(eval: u64) -> String {
        format!(r#"<event nonce="n" kind="repl-eval" at="t" eval="{eval}" status="settled">"#)
    }

    fn attached(eval: u64) -> String {
        json!({"type":"attachment","attachment":{"type":"poll_events","envelopes":[end_of(eval)]}})
            .to_string()
    }

    fn inner(id: &str) -> String {
        json!({"type":"assistant","isVirtual":true,"message":{"content":[
            {"type":"tool_use","id":id,"name":"Bash"}
        ]}})
        .to_string()
    }

    /// Scripts `a` and `b` running as evals 1 and 2, with a `Poll` waiting.
    fn two_scripts() -> Vec<String> {
        vec![
            call("a", "REPL"),
            call("b", "REPL"),
            call("p", "Poll"),
            result("a", "(dispatched #1)", Some(1)),
            result("b", "(dispatched #2)", Some(2)),
        ]
    }

    fn parent_of_inner(lines: &[String]) -> Option<String> {
        claude_events(&lines.join("\n"))
            .into_iter()
            .find_map(|event| {
                let ChatEvent::ToolStart { id, parent, .. } = event else {
                    return None;
                };
                (id == "x").then_some(parent)
            })
            .flatten()
    }

    #[rstest]
    #[case::poll_result(vec![result("p", &end_of(2), None)], Some("b"))]
    #[case::attachment(vec![attached(1)], Some("a"))]
    #[case::both_ended_together(vec![result("p", &format!("{}\n{}", end_of(1), end_of(2)), None)], None)]
    #[case::unknown_script(vec![attached(7)], None)]
    #[case::only_quoted(vec![result("p", &format!("<result>{}", end_of(1)), None)], None)]
    #[case::agent_spoke_since(vec![attached(1), call("r", "Read")], None)]
    #[case::unanswered_delivery(vec![attached(1), inner("y"), attached(2)], Some("b"))]
    #[case::next_delivery(vec![attached(1), call("p2", "Poll"), result("p2", &end_of(2), None)], Some("b"))]
    fn an_inner_call_goes_under_the_one_script_delivered(
        #[case] delivery: Vec<String>,
        #[case] want: Option<&str>,
    ) {
        let lines = [two_scripts(), delivery, vec![inner("x")]].concat();

        assert_eq!(parent_of_inner(&lines).as_deref(), want);
    }

    fn ends(lines: &[String]) -> Vec<(String, String, bool)> {
        claude_events(&lines.join("\n"))
            .into_iter()
            .filter_map(|event| {
                let ChatEvent::ToolEnd { id, output, failed } = event else {
                    return None;
                };
                Some((id, output, failed))
            })
            .collect()
    }

    #[test]
    fn a_failed_script_leads_with_its_error_and_keeps_late_output_under_poll() {
        let event = |body: &str| format!("{}\n{body}\n</event>", end_of(1));
        let lines = [
            call("a", "REPL"),
            result("a", "(dispatched #1)", Some(1)),
            call("p", "Poll"),
            result(
                "p",
                &event("<log>checking</log>\n<error>boom</error>"),
                None,
            ),
            call("q", "Poll"),
            result("q", &event("<log>late</log>"), None),
        ];

        let got = ends(&lines);

        assert_eq!(got[0], ("p".to_owned(), String::new(), false));
        assert_eq!(got[1], ("a".to_owned(), "boom\nchecking".to_owned(), true));
        assert_eq!(got[2], ("q".to_owned(), event("<log>late</log>"), false));
    }

    #[test]
    fn a_reused_script_number_ends_what_was_still_running() {
        let lines = [
            call("a", "REPL"),
            result("a", "(dispatched #1)", Some(1)),
            call("b", "REPL"),
            result("b", "(dispatched #1)", Some(1)),
        ];

        assert_eq!(
            ends(&lines),
            vec![("a".to_owned(), "Interrupted".to_owned(), true)]
        );
    }

    #[rstest]
    #[case::one(vec![call("a", "REPL"), result("a", "done", None)], Some("a"))]
    #[case::parallel(
        vec![call("a", "REPL"), call("b", "REPL"), result("a", "done", None), result("b", "done", None)],
        None
    )]
    fn an_inner_call_goes_under_the_call_that_returned_its_script(
        #[case] before: Vec<String>,
        #[case] want: Option<&str>,
    ) {
        let lines = [before, vec![inner("x")]].concat();

        assert_eq!(parent_of_inner(&lines).as_deref(), want);
    }
}
