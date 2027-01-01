//! The SDK view's sample session: a finished turn, then one still running, with a message queued behind it.

use serde_json::{Value, json};

/// The workspace the `sdk-view` scenario runs as a message stream.
pub(crate) const WS: &str = "ws1";

/// `/view/config/gui-chat`, with both settings the view needs on.
pub(crate) fn section() -> Value {
    json!({"enabled": true, "sessions": true})
}

fn commands() -> Value {
    let command = |name: &str, description: &str, builtin: bool| json!({"name": name, "description": description, "hint": "", "builtin": builtin});

    json!({"type": "commands", "commands": [
        command("clear", "Start the conversation over", true),
        command("compact", "Summarise what came before", true),
        command("context", "Show what fills the context", true),
        command("usage", "Show the plan's limits", true),
        command("ship-pr", "Commit, push and open the PR", false),
    ]})
}

/// `/view/chat/ws1`.
pub(crate) fn read() -> Value {
    let events = json!([
        {"type": "session", "id": "fixture", "model": "opus", "mode": "default"},
        commands(),
        {"type": "user", "text": "Honour the server's Retry-After when a fetch is rate limited"},
        {"type": "tool-start", "id": "t1", "name": "Read", "input": "src/planner/retry.rs", "reason": "Find the retry loop"},
        {"type": "tool-end", "id": "t1", "output": "for attempt in 0..MAX_RETRIES {"},
        {"type": "tool-start", "id": "t2", "name": "Edit", "input": "src/planner/retry.rs", "reason": "Wait as long as the server asks"},
        {"type": "detail", "id": "t2", "changed": [6, 2], "line": 19},
        {"type": "tool-end", "id": "t2", "output": "updated"},
        {"type": "assistant", "id": "m1", "text": "The loop now waits for the delay in `Retry-After`."},
        {"type": "turn-end"},
        {"type": "user", "text": "Run the planner tests"},
        {"type": "assistant", "id": "m2", "text": "Running them now."},
        {"type": "tool-start", "id": "t3", "name": "Bash", "input": "just test planner", "reason": "Test the retry delay"},
    ]);
    let next = events.as_array().map_or(0, Vec::len);

    json!({
        "state": "running",
        "next": next,
        "events": events,
        "queued": ["Then add a changelog line"],
        "turning": true,
        "tails": {"t3": "running 12 tests"},
    })
}
