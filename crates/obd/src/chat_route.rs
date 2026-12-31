//! `/chat/<ws>/*` writes to a workspace's message-stream session and `/view/chat/<ws>` reads it. A
//! write can answer a permission prompt, so it needs the human token, as a decision does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use hyper::Method;
use ob_chat::{ChatCommand, ChatSection};
use ob_section::Section as _;
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use crate::action_run::Verifier;
use crate::chat_run::{ChatHandle, CommandError};
use crate::handler::Reply;
use crate::session_run::SessionHandle;
use crate::spawn_run;

/// The header a write carries the human token in.
pub const TOKEN_HEADER: &str = "x-overbridge-human-token";
pub const BODY_MAX: usize = 1024 * 1024;

const WRITE: &str = "/chat/";
const READ: &str = "/view/chat/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Read,
    Start,
    Command,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub ws: String,
    pub verb: Verb,
}

#[must_use]
pub fn is_route(path: &str) -> bool {
    path.starts_with(WRITE) || path.starts_with(READ)
}

#[must_use]
pub fn parse(method: &Method, path: &str) -> Option<Call> {
    let (ws, verb) = match (method, path.strip_prefix(READ)) {
        (&Method::GET, Some(ws)) => (ws, Verb::Read),
        (&Method::POST, None) => {
            let (ws, verb) = path.strip_prefix(WRITE)?.split_once('/')?;
            let verb = match verb {
                "start" => Verb::Start,
                "command" => Verb::Command,
                "stop" => Verb::Stop,
                _other => return None,
            };
            (ws, verb)
        }
        _other => return None,
    };

    spawn_run::is_name(ws).then(|| Call {
        ws: ws.to_owned(),
        verb,
    })
}

/// What a call brought with it.
#[derive(Debug, Default, Clone, Copy)]
pub struct Asked<'ask> {
    pub query: &'ask str,
    pub token: Option<&'ask str>,
    pub body: &'ask [u8],
}

/// One claim per workspace, held from the check that no other driver runs until this one does.
#[derive(Debug, Clone, Default)]
pub struct Drivers(Arc<Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>>);

impl Drivers {
    pub async fn claim(&self, ws: &str) -> OwnedMutexGuard<()> {
        let claim = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(ws.to_owned())
                .or_default(),
        );

        claim.lock_owned().await
    }
}

/// What the routes answer from.
#[derive(Clone)]
pub struct Host {
    pub chat: ChatHandle,
    pub drivers: Drivers,
    pub root: PathBuf,
    pub human: Verifier,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("Host").finish_non_exhaustive()
    }
}

fn failure(status: u16, why: &str) -> Reply {
    Reply::json(status, &json!({ "error": why }))
}

/// Whether the terminal agent of `ws` runs or is about to: only one of the two may drive it.
fn in_terminal(sessions: Option<&SessionHandle>, ws: &str) -> bool {
    let id = ob_pty::agent_id(ws);

    sessions.is_some_and(|sessions| sessions.running(&id) || sessions.watched(&id))
}

fn read(chat: &ChatHandle, ws: &str, query: &str) -> Reply {
    let from = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("from="))
        .and_then(|from| from.parse().ok())
        .unwrap_or_default();
    let body = chat.events(ws, from).map_or_else(
        || json!({ "state": "none", "next": 0, "events": [] }),
        |found| {
            let state = if found.running { "running" } else { "ended" };

            json!({ "state": state, "next": found.next, "events": found.events })
        },
    );

    Reply::json(200, &body)
}

async fn start(host: &Host, sessions: Option<&SessionHandle>, ws: &str, body: &[u8]) -> Reply {
    if !spawn_run::exists(&host.root, ws) {
        return failure(404, &format!("no workspace {ws}"));
    }
    let _driver = host.drivers.claim(ws).await;
    if in_terminal(sessions, ws) {
        return failure(409, &format!("a terminal agent runs {ws}"));
    }
    let fresh = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get("fresh")?.as_bool())
        .unwrap_or_default();

    match host.chat.start(ws, fresh).await {
        Ok(started) => Reply::json(200, &json!({ "started": started })),
        Err(error) => failure(502, &error.to_string()),
    }
}

fn command(chat: &ChatHandle, ws: &str, body: &[u8]) -> Reply {
    let Ok(command) = serde_json::from_slice::<ChatCommand>(body) else {
        return failure(400, "bad command");
    };

    match chat.command(ws, command) {
        Ok(()) => Reply::json(200, &json!({ "ok": true })),
        Err(error @ CommandError::NoSession) => failure(404, &error.to_string()),
        Err(error @ CommandError::Refused(_)) => failure(409, &error.to_string()),
        Err(error @ CommandError::Stuck) => failure(503, &error.to_string()),
    }
}

pub async fn answer(
    host: &Host,
    sessions: Option<&SessionHandle>,
    call: &Call,
    asked: Asked<'_>,
) -> Reply {
    let ws = call.ws.as_str();
    if call.verb != Verb::Read && !asked.token.is_some_and(|token| (host.human)(token)) {
        return failure(403, "this needs the human token");
    }

    match call.verb {
        Verb::Read => read(&host.chat, ws, asked.query),
        Verb::Start => start(host, sessions, ws, asked.body).await,
        Verb::Command => command(&host.chat, ws, asked.body),
        Verb::Stop => Reply::json(200, &json!({ "stopped": host.chat.stop(ws).await })),
    }
}

/// Whether the root's config turns message-stream sessions on.
#[must_use]
pub fn enabled(root: &Path) -> bool {
    ob_config::load_root_raw(&root.join("config.yml"))
        .is_ok_and(|config| ChatSection::load(&config).is_ok_and(|chat| chat.sessions))
}

/// The host over `root`, its launches read from the root's own settings.
#[must_use]
pub fn host(root: &Path, human: Verifier, publish: crate::chat_run::Publish) -> Host {
    Host {
        chat: ChatHandle::new(spawn_run::chat_launcher(root), publish)
            .with_meta(crate::files::meta_dir(root)),
        drivers: Drivers::default(),
        root: root.to_path_buf(),
        human,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn call(ws: &str, verb: Verb) -> Call {
        Call {
            ws: ws.to_owned(),
            verb,
        }
    }

    #[rstest]
    #[case::read(Method::GET, "/view/chat/w1", Some(call("w1", Verb::Read)))]
    #[case::start(Method::POST, "/chat/w1/start", Some(call("w1", Verb::Start)))]
    #[case::command(Method::POST, "/chat/w1/command", Some(call("w1", Verb::Command)))]
    #[case::stop(Method::POST, "/chat/w1/stop", Some(call("w1", Verb::Stop)))]
    #[case::wrong_method(Method::GET, "/chat/w1/start", None)]
    #[case::unknown_verb(Method::POST, "/chat/w1/dance", None)]
    #[case::not_a_name(Method::POST, "/chat/@root/start", None)]
    fn routes(#[case] method: Method, #[case] path: &str, #[case] want: Option<Call>) {
        assert_eq!(parse(&method, path), want);
    }

    #[rstest]
    #[case::unset("", false)]
    #[case::turned_on("gui-chat:\n  sessions: true\n", true)]
    fn sessions_are_off_until_turned_on(#[case] config: &str, #[case] want: bool) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.yml"), config).unwrap();

        assert_eq!(enabled(dir.path()), want);
    }

    #[rstest]
    #[case::no_token(Verb::Start, None, "", 403)]
    #[case::wrong_token(Verb::Command, Some("no"), "", 403)]
    #[case::no_workspace(Verb::Start, Some("yes"), "", 404)]
    #[case::not_a_command(Verb::Command, Some("yes"), "{}", 400)]
    #[case::no_session(Verb::Command, Some("yes"), r#"{"type":"interrupt"}"#, 404)]
    #[case::read_needs_no_token(Verb::Read, None, "", 200)]
    #[tokio::test]
    async fn a_call_is_answered(
        #[case] verb: Verb,
        #[case] token: Option<&str>,
        #[case] body: &str,
        #[case] status: u16,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let host = host(
            dir.path(),
            Arc::new(|token| token == "yes"),
            Arc::new(|_key| {}),
        );
        let call = Call {
            ws: "w1".to_owned(),
            verb,
        };
        let asked = Asked {
            query: "",
            token,
            body: body.as_bytes(),
        };

        assert_eq!(answer(&host, None, &call, asked).await.status, status);
    }
}
