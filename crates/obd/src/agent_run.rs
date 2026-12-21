//! `POST /agent/ensure/<ws>`: the session a GUI attaches to for a workspace's agent or an orchestration tab, started when it is not running.
//!
//! The launch is the spawn spec of `GET /ws/<ws>/spawn/agent` (`@root` and `@explore` too, percent-encoded), run in the session host
//! under `agent-<ws>`, or `orchestration-<tab>` for a tab. The session is not supervised. An answer is `{"id": "<session id>"}`.

use serde_json::{Value, json};

use crate::handler::Reply;
use crate::session_route::{Call, valid_id};
use crate::session_run::{self, SessionHandle};
use crate::spawn_run;
use crate::view_run::ViewHandle;

pub(crate) const PREFIX: &str = "/agent/ensure/";

/// The percent-encoded name of `/agent/ensure/<name>`; none for any other path.
#[must_use]
pub(crate) fn named(path: &str) -> Option<&str> {
    let name = path.strip_prefix(PREFIX)?;

    (!name.is_empty() && !name.contains('/')).then_some(name)
}

/// The session a name runs in: `agent-<ws>`, and `orchestration-<tab>` for an orchestration tab, which no `agent-<ws>` id can equal.
fn session_id(name: &str) -> String {
    name.strip_prefix('@').map_or_else(
        || ob_pty::agent_id(name),
        |tab| format!("orchestration-{tab}"),
    )
}

fn failure(status: u16, why: &str) -> Reply {
    Reply::json(status, &json!({ "error": why }))
}

/// Ensure the session of `encoded` (what `named` gave) runs, and answer its id.
pub(crate) async fn answer(sessions: &SessionHandle, view: &ViewHandle, encoded: &str) -> Reply {
    let Some(name) = spawn_run::decode(encoded) else {
        return failure(400, "bad workspace name");
    };
    let id = session_id(&name);

    if !valid_id(&id) {
        return failure(400, "bad session id");
    }
    if sessions.running(&id) {
        return Reply::json(200, &json!({ "id": id }));
    }
    let found = spawn_run::answer(&view.root, &view.program, encoded).await;

    if found.status != 200 {
        return found;
    }
    let Ok(spec) = serde_json::from_str::<Value>(&found.body) else {
        return failure(502, "the spawn spec is not JSON");
    };
    let body = json!({
        "id": id,
        "argv": spec.get("argv"),
        "env": spec.get("env"),
        "cwd": spec.get("cwd"),
    });

    sessions.clear(&id);
    let started = session_run::answer(sessions, &Call::Spawn, body.to_string().as_bytes());

    // a second ensure that lost the race finds the session the first one started
    if started.status == 200 || sessions.running(&id) {
        Reply::json(200, &json!({ "id": id }))
    } else {
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ensure_path_names_a_session() {
        assert_eq!(
            [
                named("/agent/ensure/w1"),
                named("/agent/ensure/%40root"),
                named("/agent/ensure/"),
                named("/agent/ensure/a/b"),
                named("/agent/other/w1"),
            ],
            [Some("w1"), Some("%40root"), None, None, None]
        );
    }

    #[test]
    fn a_tab_has_its_own_session_id() {
        assert_eq!(
            [
                session_id("w1"),
                session_id("@root"),
                session_id("@explore")
            ],
            ["agent-w1", "orchestration-root", "orchestration-explore"]
        );
    }
}
