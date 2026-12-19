//! The panes' side of the daemon action API: post one action to obd and read how it ended.

use ob_tui_action::{ROUTE, Reply, Request};
use serde_json::{Map, Value};

/// How long a pane waits for an action to end; the daemon bounds the command itself.
const WAIT: std::time::Duration = std::time::Duration::from_mins(11);

/// Asks the daemon to decide a request the user confirmed in the pane.
///
/// `verdict` is `approve`, `workspace` or `deny`. The key is the request, its digest and the verdict, so two frontends that show the same
/// request settle it once.
#[must_use]
pub fn decide_request(
    client: &obd_client::Client,
    verdict: &str,
    id: &str,
    digest: &str,
) -> Option<ob_request_cmd::DaemonDecision> {
    let mut args = Map::new();

    args.insert("id".to_owned(), id.into());
    args.insert("digest".to_owned(), digest.into());

    if verdict == "workspace" {
        args.insert("workspace".to_owned(), true.into());
    }
    let action = if verdict == "deny" {
        "request.deny"
    } else {
        "request.approve"
    };
    let reply = call(client, action, args, &format!("{id}:{digest}:{verdict}"))?;

    Some(ob_request_cmd::DaemonDecision {
        ok: reply.status == ob_tui_action::Status::Done,
        text: if reply.output.trim().is_empty() {
            reply.error.unwrap_or_default()
        } else {
            reply.output
        },
    })
}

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
