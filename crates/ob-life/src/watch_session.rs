//! The age and size of a workspace's last conversation, for `watch.session: auto`.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use ob_watch::LastSession;
use serde_json::Value;

use crate::Ctx;
use crate::layout::agent_dir;

/// The end of a transcript that is searched for its last reply.
const TAIL: u64 = 1 << 20;

/// None with no transcript, or none that says how much it holds.
pub(crate) fn last_session(ctx: &Ctx<'_>, ws: &str, repos: &[String]) -> Option<LastSession> {
    let folder = ob_launch::transcript_dir(ctx.var, &agent_dir(ctx, ws, repos))?;
    let (at_ms, path) = std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "jsonl"))
        .filter_map(|path| Some((modified_ms(&path)?, path)))
        .max()?;

    Some(LastSession {
        idle_minutes: ctx.now_ms.saturating_sub(at_ms) / 60_000,
        context_tokens: context_tokens(&tail(&path)?)?,
    })
}

fn modified_ms(path: &Path) -> Option<u64> {
    let at = path.metadata().ok()?.modified().ok()?;

    u64::try_from(at.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let skip = file.metadata().ok()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(skip)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes).ok()?;

    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What the last reply of the main conversation read, cached or not; none when it has compacted since.
fn context_tokens(transcript: &str) -> Option<u64> {
    let mut entries = transcript
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .take_while(|entry| {
            entry.get("subtype").and_then(Value::as_str) != Some("compact_boundary")
        });

    entries.find_map(|entry| {
        if entry.get("type").and_then(Value::as_str) != Some("assistant")
            || entry.get("isSidechain").and_then(Value::as_bool) == Some(true)
        {
            return None;
        }
        let usage = entry.pointer("/message/usage")?.as_object()?;

        let tokens: u64 = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .filter_map(|key| usage.get(*key)?.as_u64())
        .sum();

        // an API error is written as a reply that read nothing
        (tokens > 0).then_some(tokens)
    })
}

#[cfg(test)]
mod tests {
    use super::context_tokens;

    #[test]
    fn counts_the_last_main_reply() {
        let transcript = concat!(
            r#"{"type":"assistant","message":{"usage":{"input_tokens":1}}}"#,
            "\n",
            r#"{"type":"assistant","message":{"usage":{"input_tokens":3,"cache_read_input_tokens":7,"cache_creation_input_tokens":11}}}"#,
            "\n",
            r#"{"type":"assistant","isSidechain":true,"message":{"usage":{"input_tokens":500}}}"#,
            "\n",
            r#"{"type":"assistant","message":{"usage":{"input_tokens":0}}}"#,
            "\n",
            r#"{"type":"user"}"#,
        );
        let compacted = format!("{transcript}\n{}", r#"{"subtype":"compact_boundary"}"#);

        assert_eq!(context_tokens(transcript), Some(21));
        assert_eq!(context_tokens(&compacted), None);
        assert_eq!(context_tokens("cut {"), None);
    }
}
