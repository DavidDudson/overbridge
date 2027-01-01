//! `POST /agent/ensure/<ws>`: the session a GUI attaches to for a workspace's agent or an orchestration tab, started when it is not running.
//!
//! The launch is the spawn spec of `GET /ws/<ws>/spawn/agent` (`@root` and `@explore` too, percent-encoded), run in the session host
//! under `agent-<ws>`, or `orchestration-<tab>` for a tab. Every session is supervised: a workspace's agent resumes its
//! conversation when it exits, and a tab starts a fresh one. A workspace's body may name a first `prompt` and
//! `resume`. An answer is `{"id": "<session id>", "started": <bool>}`.

use std::path::Path;

use ob_ws::{LaunchRole, ORCHESTRATOR_LAUNCH_PROMPT};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::files::meta_dir;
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
    if name.starts_with('@') {
        ob_pty::orchestration_id(name)
    } else {
        ob_pty::agent_id(name)
    }
}

fn failure(status: u16, why: &str) -> Reply {
    Reply::json(status, &json!({ "error": why }))
}

/// A tab's program starts fresh each time it ends.
fn fresh(tab: &str, root: &Path, spec: &Value) -> Value {
    let argv: Vec<&str> = spec
        .get("argv")
        .and_then(Value::as_array)
        .map_or_default(|words| words.iter().filter_map(Value::as_str).collect());
    // the opening prompt is what a restart swaps for `--continue`
    let (head, extra) = match argv.as_slice() {
        [head @ .., dashes @ "--", prompt] if *prompt == ORCHESTRATOR_LAUNCH_PROMPT => {
            (head, vec![*dashes, *prompt])
        }
        all => (all, Vec::new()),
    };

    json!({
        "ws": tab,
        "meta": meta_dir(root),
        "head": head,
        "extra": extra,
        "fresh": true,
    })
}

async fn tab_body(root: &Path, (tab, encoded): (&str, &str), id: &str) -> Result<Value, Reply> {
    let found = spawn_run::answer(root, encoded).await;

    if found.status != 200 {
        return Err(found);
    }
    let spec = serde_json::from_str::<Value>(&found.body)
        .map_err(|_bad| failure(502, "the spawn spec is not JSON"))?;

    Ok(json!({
        "id": id,
        "env": spec.get("env"),
        "cwd": spec.get("cwd"),
        "supervise": fresh(tab, root, &spec),
    }))
}

/// The session spawn body of a workspace's agent.
async fn workspace_body(
    root: &Path,
    (ws, encoded): (&str, &str),
    id: &str,
    ask: &Ask,
) -> Result<Value, Reply> {
    let start = spawn_run::supervised_start(root, encoded, ask.role()).await?;
    let extra = ask.extra();

    Ok(json!({
        "id": id,
        "env": start.env,
        "cwd": start.cwd,
        "supervise": {
            "ws": ws,
            "meta": meta_dir(root),
            "head": start.head,
            "extra": extra,
            "tail": start.tail,
            "launchEnv": start.launch_env,
            "checkWake": ask.check_wake,
        },
    }))
}

/// An existing supervisor of the agent keeps the job: two supervisors would share one launcher file and relaunch request.
fn beside_a_supervisor(root: &Path, name: &str, mut body: Value) -> Value {
    let supervised = ob_pty::supervise::read_launcher(&meta_dir(root), name)
        .is_some_and(|launcher| ob_fs::liveness::pid_alive(launcher.pid));
    if supervised && let Some(fields) = body.as_object_mut() {
        fields.remove("supervise");
    }

    body
}

/// What a start of a workspace's agent is asked to do. A tab takes neither.
#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Ask {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    resume: bool,
    /// A finished check or message started it, so it takes the `check-wake` launch settings.
    #[serde(default, rename = "checkWake")]
    check_wake: bool,
}

impl Ask {
    /// An empty body asks for a plain start.
    fn parse(body: &[u8]) -> Result<Self, serde_json::Error> {
        if body.is_empty() {
            return Ok(Self::default());
        }

        serde_json::from_slice(body)
    }

    const fn role(&self) -> LaunchRole {
        if self.check_wake {
            LaunchRole::CheckWake
        } else {
            LaunchRole::Implementer
        }
    }

    /// The arguments of the first start.
    fn extra(&self) -> Vec<String> {
        let resume = self.resume.then(|| "--continue".to_owned());
        let prompt = (!self.prompt.is_empty()).then(|| ["--".to_owned(), self.prompt.clone()]);

        resume
            .into_iter()
            .chain(prompt.into_iter().flatten())
            .collect()
    }
}

/// Ensure the session of `encoded` (what `named` gave) runs, and answer its id and whether this call started it.
pub(crate) async fn answer(
    sessions: &SessionHandle,
    view: &ViewHandle,
    encoded: &str,
    body: &[u8],
) -> Reply {
    let Ok(ask) = Ask::parse(body) else {
        return failure(400, "body must be {prompt?, resume?, checkWake?}");
    };
    let Some(name) = spawn_run::decode(encoded) else {
        return failure(400, "bad workspace name");
    };
    let id = session_id(&name);

    if !valid_id(&id) {
        return failure(400, "bad session id");
    }
    // a parked agent comes back on its conversation before anything can start a new one
    if let Err(why) = sessions.resume(&id).await {
        return failure(503, why);
    }
    // a supervised session that is between two starts is not replaced
    if sessions.running(&id) || sessions.watched(&id) {
        return Reply::json(200, &json!({ "id": id, "started": false }));
    }
    if !name.starts_with('@') && session_run::iceboxed(&meta_dir(&view.root), &name) {
        return failure(
            409,
            &format!(
                "{name} is {}. Thaw it to start its agent",
                session_run::held_phrase(&meta_dir(&view.root), &name)
            ),
        );
    }
    let built = if name.starts_with('@') {
        tab_body(&view.root, (&name, encoded), &id).await
    } else {
        workspace_body(&view.root, (&name, encoded), &id, &ask).await
    };
    let body = match built {
        Ok(body) => beside_a_supervisor(&view.root, &name, body),
        Err(reply) => return reply,
    };

    sessions.clear(&id);
    let started = session_run::answer(sessions, &Call::Spawn, body.to_string().as_bytes());

    // a second ensure that lost the race finds the session the first one started
    if started.status == 200 || sessions.running(&id) {
        Reply::json(200, &json!({ "id": id, "started": started.status == 200 }))
    } else {
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_becomes_the_first_arguments() {
        let extra = |body: &str| Ask::parse(body.as_bytes()).map(|ask| ask.extra()).ok();

        assert_eq!(
            [
                extra(""),
                extra(r#"{"resume":true}"#),
                extra(r#"{"prompt":"/loop-item 1","resume":true}"#),
                extra("nope"),
            ],
            [
                Some(vec![]),
                Some(vec!["--continue".to_owned()]),
                Some(
                    ["--continue", "--", "/loop-item 1"]
                        .map(str::to_owned)
                        .to_vec()
                ),
                None,
            ]
        );
    }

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
    fn a_restart_of_the_orchestrator_swaps_only_its_opening_prompt() {
        let spec = json!({"argv": ["claude", "--model", "opus", "--", ORCHESTRATOR_LAUNCH_PROMPT]});

        let body = fresh("@root", Path::new("/r"), &spec);

        assert_eq!(
            (&body["head"], &body["extra"], &body["fresh"]),
            (
                &json!(["claude", "--model", "opus"]),
                &json!(["--", ORCHESTRATOR_LAUNCH_PROMPT]),
                &json!(true)
            )
        );
    }

    #[tokio::test]
    async fn a_workspace_agent_is_supervised_with_its_launch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());
        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(
            meta.join("state.json"),
            r#"{"version":1,"workspaces":{"w1":{"repos":{}}}}"#,
        )
        .expect("state");

        let body = workspace_body(dir.path(), ("w1", "w1"), "agent-w1", &Ask::default())
            .await
            .map_err(|reply| reply.body)
            .expect("a launch");

        let supervise = &body["supervise"];
        let head: Vec<&str> = supervise["head"]
            .as_array()
            .expect("head")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            (
                &body["id"],
                &supervise["ws"],
                &supervise["meta"],
                &supervise["fresh"],
                head.contains(&"claude"),
                head.contains(&ob_launch::EXTRA_MARKER),
            ),
            (
                &json!("agent-w1"),
                &json!("w1"),
                &json!(meta),
                &Value::Null,
                true,
                false,
            )
        );
    }

    #[rstest::rstest]
    #[case::no_pane(None, true)]
    #[case::live_pane(Some(std::process::id()), false)]
    #[case::pane_gone(Some(u32::MAX), true)]
    fn an_agent_a_live_pane_supervises_is_left_to_it(
        #[case] launcher: Option<u32>,
        #[case] supervised: bool,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());
        std::fs::create_dir_all(meta.join("agent")).expect("meta");
        if let Some(pid) = launcher {
            let line = ob_pty::supervise::Launcher { pid, child: pid };
            ob_pty::supervise::write_launcher(&meta, "w1", line).expect("launcher");
        }

        let body = beside_a_supervisor(dir.path(), "w1", json!({"supervise": {}}));

        assert_eq!(body.get("supervise").is_some(), supervised);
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
