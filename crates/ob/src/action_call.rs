//! The panes' side of the daemon action API: post one action to obd and read how it ended.

use ob_tui_action::{ROUTE, Reply, Request};
use serde_json::{Map, Value};

/// How long a pane waits for an action to end; the daemon bounds the command itself.
const WAIT: std::time::Duration = std::time::Duration::from_mins(11);

#[must_use]
/// Runs `action` in the daemon. None when the daemon cannot take it (no daemon, actions off, an old version, a refusal), so the pane
/// does the work itself as it always did.
pub fn call(
    client: &obd_client::Client,
    action: &str,
    args: Map<String, Value>,
    key: &str,
) -> Option<Reply> {
    let body = serde_json::to_string(&Request::new(action, args, key, "tui")).ok()?;
    let answer = client.call(
        "POST",
        ROUTE,
        &obd_client::CallOptions {
            timeout: Some(WAIT),
            body: Some(body),
        },
    )?;

    Reply::from_http(answer.status, &answer.body)
}
