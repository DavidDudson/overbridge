//! `/chat/<ws>/*` writes to a workspace's message-stream session and `/view/chat/<ws>` reads it. A
//! write can answer a permission prompt, so it needs the human token, as a decision does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hyper::Method;
use ob_chat::{ChatCommand, ChatSection};
use ob_section::Section as _;
use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;

use crate::action_run::Verifier;
use crate::chat_run::{ChatHandle, CommandError, Held};
use crate::handler::Reply;
use crate::session_run::SessionHandle;
use crate::spawn_run;

/// The header a write carries the human token in.
pub const TOKEN_HEADER: &str = "x-overbridge-human-token";
pub const BODY_MAX: usize = 1024 * 1024;

const WRITE: &str = "/chat/";
const READ: &str = "/view/chat/";
const TURN_RUNS: &str = "a turn is running";
const PROMPT_OPEN: &str = "a prompt is waiting for an answer";
const MESSAGE_QUEUED: &str = "a message is queued";
/// How long the terminal agent has to leave before it is killed.
const STOP_WAIT: Duration = Duration::from_secs(10);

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
        || json!({ "state": "none", "next": 0, "events": [], "queued": [] }),
        |found| {
            let state = if found.running { "running" } else { "ended" };

            let mut body = json!({
                "state": state,
                "next": found.next,
                "events": found.events,
                "queued": found.queued,
                "turning": found.turning,
            });
            if !found.tails.is_empty()
                && let Some(fields) = body.as_object_mut()
            {
                fields.insert("tails".to_owned(), json!(found.tails));
            }

            body
        },
    );

    Reply::json(200, &body)
}

fn flag(body: &[u8], name: &str) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get(name)?.as_bool())
        .unwrap_or_default()
}

/// Why the terminal agent of `ws` must not be stopped now.
fn terminal_busy(root: &Path, ws: &str) -> Option<&'static str> {
    let meta = ob_fs::MetaDir::open(root).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let state = ob_fs::liveness::agent_state(meta.as_ref(), ws, now, &ob_fs::liveness::pid_alive)?;

    match state.as_str() {
        "busy" => Some(TURN_RUNS),
        "waiting" => Some(PROMPT_OPEN),
        "bg" => Some("background work is running"),
        _other => None,
    }
}

/// Ends the terminal agent of `ws`, only between its turns.
async fn take_over(host: &Host, sessions: &SessionHandle, ws: &str) -> Result<(), Reply> {
    if let Some(why) = terminal_busy(&host.root, ws) {
        return Err(failure(409, why));
    }
    if !sessions.end_agent(&ob_pty::agent_id(ws), STOP_WAIT).await {
        return Err(failure(502, "the terminal agent did not stop"));
    }

    Ok(())
}

async fn start(host: &Host, sessions: Option<&SessionHandle>, ws: &str, body: &[u8]) -> Reply {
    if let Some((status, why)) = spawn_run::missing(&host.root, ws) {
        return failure(status, &why);
    }
    let _driver = host.drivers.claim(ws).await;
    if in_terminal(sessions, ws) {
        let Some(sessions) = sessions.filter(|_| flag(body, "takeover")) else {
            return failure(409, &format!("a terminal agent runs {ws}"));
        };
        if let Err(refused) = take_over(host, sessions, ws).await {
            return refused;
        }
    }

    match host.chat.start(ws, flag(body, "fresh")).await {
        Ok(started) => Reply::json(200, &json!({ "started": started })),
        Err(error) => failure(502, &error.to_string()),
    }
}

/// Why the chat session of `ws` must not be stopped now; its hooks record the work it left in the background.
fn chat_busy(host: &Host, ws: &str) -> Option<&'static str> {
    match host.chat.held(ws) {
        Some(Held::Turn) => Some(TURN_RUNS),
        Some(Held::Queued) => Some(MESSAGE_QUEUED),
        Some(Held::Prompt) => Some(PROMPT_OPEN),
        None => terminal_busy(&host.root, ws),
    }
}

/// With `idle`, only between turns and with no prompt open.
async fn stop(host: &Host, ws: &str, body: &[u8]) -> Reply {
    // an unconditional stop must not wait for a start it is there to cancel
    let idle = flag(body, "idle");
    let _driver = if idle {
        Some(host.drivers.claim(ws).await)
    } else {
        None
    };
    if idle && let Some(why) = chat_busy(host, ws) {
        return failure(409, why);
    }

    Reply::json(200, &json!({ "stopped": host.chat.stop(ws).await }))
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
        Verb::Stop => stop(host, ws, asked.body).await,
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
    #[case::busy("busy", Some(TURN_RUNS))]
    #[case::asking("waiting", Some(PROMPT_OPEN))]
    #[case::between_turns("done", None)]
    fn a_terminal_agent_is_taken_over_only_between_turns(
        #[case] state: &str,
        #[case] want: Option<&str>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let agent = dir.path().join(".overbridge").join("agent");
        std::fs::create_dir_all(&agent).unwrap();
        std::fs::write(agent.join("w1.json"), json!({ "state": state }).to_string()).unwrap();

        assert_eq!(terminal_busy(dir.path(), "w1"), want);
    }

    #[rstest]
    #[case::idle_only(r#"{"idle":true}"#, 409, true)]
    #[case::either_way("", 200, false)]
    #[tokio::test]
    async fn a_stop_waits_for_the_turn_only_when_asked(
        #[case] body: &str,
        #[case] status: u16,
        #[case] still_runs: bool,
    ) {
        let mut host = host(Path::new("."), Arc::new(|_token| true), Arc::new(|_key| {}));
        host.chat = crate::chat_run::tests::fake(crate::chat_run::tests::GUARDED);
        host.chat.start("w1", false).await.unwrap();
        let send = ChatCommand::Send {
            text: "list".to_owned(),
        };
        host.chat.command("w1", send).unwrap();
        let call = Call {
            ws: "w1".to_owned(),
            verb: Verb::Stop,
        };
        let asked = Asked {
            query: "",
            token: Some("yes"),
            body: body.as_bytes(),
        };

        let reply = answer(&host, None, &call, asked).await;

        assert_eq!(
            (reply.status, host.chat.running("w1")),
            (status, still_runs)
        );
    }

    #[tokio::test]
    async fn an_idle_stop_keeps_background_work() {
        let dir = tempfile::tempdir().unwrap();
        let agent = dir.path().join(".overbridge").join("agent");
        std::fs::create_dir_all(&agent).unwrap();
        let record = json!({ "state": "done", "bg": [std::process::id()] });
        std::fs::write(agent.join("w1.json"), record.to_string()).unwrap();
        let host = host(dir.path(), Arc::new(|_token| true), Arc::new(|_key| {}));
        let call = Call {
            ws: "w1".to_owned(),
            verb: Verb::Stop,
        };
        let asked = Asked {
            query: "",
            token: Some("yes"),
            body: br#"{"idle":true}"#,
        };

        assert_eq!(answer(&host, None, &call, asked).await.status, 409);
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
