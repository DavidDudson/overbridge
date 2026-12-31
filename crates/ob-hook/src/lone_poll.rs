//! Whether a model `Poll` came in a reply of its own (`guard.lone-poll`). Anything unreadable is
//! [`Sent::Unknown`], which is never refused: the rule must not stop a result from arriving.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::PathBuf;

use serde_json::Value;

use crate::util::str_field;

/// What a refused lone `Poll` is told.
pub(crate) const REASON: &str = "a lone Poll spends a request on waiting. End your turn instead: a finished script, subagent, command, check or watch delivers its result to this session and wakes you";

/// How much of a transcript's end is searched: a reply's calls are its newest lines.
const TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// How a `Poll` was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sent {
    /// With a `REPL` call in the same reply, or by the harness.
    Paired,
    Lone,
    /// The call is not in the transcript.
    Unknown,
}

/// The assistant message id and tool uses of each transcript line that has any.
fn tool_uses(line: &str) -> Option<(String, Vec<(String, String)>)> {
    if !line.contains("\"tool_use\"") {
        return None;
    }

    let record: Value = serde_json::from_str(line).ok()?;
    let message = record.get("message")?;
    let uses = message
        .get("content")?
        .as_array()?
        .iter()
        .filter(|block| str_field(block, "type") == Some("tool_use"))
        .filter_map(|block| {
            Some((
                str_field(block, "id")?.to_owned(),
                str_field(block, "name")?.to_owned(),
            ))
        })
        .collect();

    Some((str_field(message, "id")?.to_owned(), uses))
}

/// How the call `id` was sent, going by the transcript lines.
fn sent_in(transcript: &str, id: &str) -> Sent {
    let messages: Vec<_> = transcript.lines().filter_map(tool_uses).collect();
    let Some((own, _)) = messages
        .iter()
        .rev()
        .find(|(_, uses)| uses.iter().any(|(call, _)| call == id))
    else {
        return Sent::Unknown;
    };
    let with_repl = messages
        .iter()
        .filter(|(message, _)| message == own)
        .flat_map(|(_, uses)| uses)
        .any(|(_, name)| name == "REPL");

    if with_repl { Sent::Paired } else { Sent::Lone }
}

/// The calling agent's own transcript: a subagent's sits beside the session's.
fn transcript_of(input: &Value) -> Option<PathBuf> {
    let session = PathBuf::from(str_field(input, "transcript_path")?);
    let Some(agent) = str_field(input, "agent_id") else {
        return Some(session);
    };
    let plain = agent
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');

    plain.then(|| {
        session
            .with_extension("")
            .join("subagents")
            .join(format!("agent-{agent}.jsonl"))
    })
}

fn tail(path: &std::path::Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let length = file
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)?
        .len();
    let mut bytes = Vec::new();

    file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .ok()?;
    file.take(TAIL_BYTES).read_to_end(&mut bytes).ok()?;

    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// How the `Poll` in the hook payload `input` was sent.
pub(crate) fn sent(input: &Value) -> Sent {
    let Some(id) = str_field(input, "tool_use_id") else {
        return Sent::Unknown;
    };

    // the harness's own delivery `Poll`
    if id.starts_with("poll_") {
        return Sent::Paired;
    }

    transcript_of(input)
        .and_then(|path| tail(&path))
        .map_or(Sent::Unknown, |text| sent_in(&text, id))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn line(message: &str, id: &str, name: &str) -> String {
        json!({"type": "assistant", "message": {"id": message, "content": [{"type": "tool_use", "id": id, "name": name}]}}).to_string()
    }

    #[rstest]
    #[case::alone("lone", Sent::Lone)]
    #[case::after_a_repl_call_of_its_reply("paired", Sent::Paired)]
    #[case::before_a_repl_call_of_its_reply("first", Sent::Paired)]
    #[case::not_written_yet("absent", Sent::Unknown)]
    fn a_poll_is_paired_only_by_a_repl_call_of_the_same_reply(
        #[case] id: &str,
        #[case] want: Sent,
    ) {
        let transcript = [
            "half a li".to_owned(),
            line("m1", "r1", "REPL"),
            line("m2", "lone", "Poll"),
            line("m3", "r2", "REPL"),
            line("m3", "paired", "Poll"),
            line("m4", "first", "Poll"),
            line("m4", "r3", "REPL"),
        ]
        .join("\n");

        assert_eq!(sent_in(&transcript, id), want);
    }

    #[rstest]
    #[case::the_harness(json!({"tool_use_id": "poll_1"}), Sent::Paired)]
    #[case::no_transcript(json!({"tool_use_id": "t", "transcript_path": "/nonexistent/s.jsonl"}), Sent::Unknown)]
    #[case::no_call_id(json!({}), Sent::Unknown)]
    fn payloads_without_a_transcript_line(#[case] input: Value, #[case] want: Sent) {
        assert_eq!(sent(&input), want);
    }

    #[rstest]
    #[case::the_session(None, Some("/p/s.jsonl"))]
    #[case::a_subagent(Some("a1"), Some("/p/s/subagents/agent-a1.jsonl"))]
    #[case::an_id_that_is_a_path(Some("../x"), None)]
    fn a_subagent_has_its_own_transcript(#[case] agent: Option<&str>, #[case] want: Option<&str>) {
        let mut input = json!({"transcript_path": "/p/s.jsonl"});

        if let Some(agent) = agent {
            input["agent_id"] = agent.into();
        }

        assert_eq!(transcript_of(&input), want.map(PathBuf::from));
    }
}
