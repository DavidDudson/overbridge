use serde_json::Value;

use crate::event::ChatEvent;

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
        .flat_map(|line| line_events(&line))
        .collect()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn line_events(line: &Value) -> Vec<ChatEvent> {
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
    let blocks = content.and_then(Value::as_array).into_iter().flatten();
    match kind {
        "user" => blocks.filter_map(user_block).collect(),
        "assistant" => {
            let id = field(message, "id");
            blocks.filter_map(|block| agent_block(id, block)).collect()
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
            input: block.get("input").map_or_default(argument),
        }),
        _other => None,
    }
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
        "pattern",
        "url",
        "query",
        "description",
        "code",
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
        vec![ChatEvent::ToolStart { id: "t1".to_owned(), parent: None, name: "Bash".to_owned(), input: "ls".to_owned() }]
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
}
