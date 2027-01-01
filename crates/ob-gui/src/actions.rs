//! Posts [`ActionCall`]s to obd's `/v1/action`; the window runs nothing itself. A decision only a person may make carries the
//! human token from obd's folder, and its idempotency key names what the person was shown, so two frontends deciding the same
//! thing are one decision to obd.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use ob_action::{Action, HUMAN_TOKEN_FILE, ROUTE, Request, Response, SCHEMA_VERSION, Status};
use ob_gui_views::{ActionCall, PromptReply};
use serde_json::Value;

use crate::daemon::Daemon;

const META: &str = ".overbridge";
pub(crate) const DOWN: &str = "server disconnected";

/// The header obd reads the human token of a `/chat/*` write from.
const TOKEN_HEADER: &str = "x-overbridge-human-token";

pub(crate) struct Actions {
    root: PathBuf,
    daemon: Option<Daemon>,
    /// Part of each idempotency key.
    sent: u64,
    /// Keeps a reused pid from repeating a key.
    session: String,
    stub: bool,
}

fn no_daemon() -> String {
    "No server: actions unavailable".to_owned()
}

/// Only what obd accepts in a key.
fn word(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other @ (Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::Array(_)
        | Value::Object(_)) => other.to_string(),
    }
}

fn joined(call: &ActionCall, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| call.args.get(*name).map_or_else(String::new, word))
        .collect::<Vec<_>>()
        .join(":")
}

/// FNV-1a digest, so a note can be part of a key made only of word characters.
fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });

    format!("{hash:016x}")
}

const BINDING_WAIT: Duration = Duration::from_secs(35);
const REVIEW_WAIT: Duration = Duration::from_secs(150);
const START_WAIT: Duration = Duration::from_secs(610);

/// The terminal frontend's key form, so a repeat from any frontend gets the first answer: `<id>:<digest>:<once|workspace|deny>`.
/// A proposal decision has no such key: each press is its own request.
fn decision_key(call: &ActionCall) -> String {
    if call.action == Action::ReviewApprove {
        return format!(
            "review:{}:{}",
            joined(call, &["workspace"]),
            digest(&joined(call, &["since"]))
        );
    }
    let scope = if call.action == Action::RequestStop {
        "stop"
    } else if call.action == Action::RequestDeny {
        "deny"
    } else if call.args.get("workspace").and_then(Value::as_bool) == Some(true) {
        "workspace"
    } else {
        "once"
    };

    let key = format!("{}:{scope}", joined(call, &["id", "digest"]));

    match call.args.get("note") {
        Some(note) => format!("{key}:{}", digest(&word(note))),
        None => key,
    }
}

impl Actions {
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>) -> Self {
        Self {
            root,
            daemon,
            sent: 0,
            stub: false,
            session: format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_nanos())
            ),
        }
    }

    #[cfg(test)]
    pub(crate) const fn sent(&self) -> u64 {
        self.sent
    }

    /// Decisions on a stub carry a made-up token, so the root's real one is never read or sent to it.
    pub(crate) const fn use_stub(&mut self) {
        self.stub = true;
    }

    /// None when this user cannot read obd's token.
    pub(crate) fn human_token(&self) -> Option<String> {
        if self.stub {
            return Some("stub".to_owned());
        }
        let text = std::fs::read_to_string(self.root.join(META).join(HUMAN_TOKEN_FILE)).ok()?;

        Some(text.trim().to_owned()).filter(|token| !token.is_empty())
    }

    /// Sends a person's answer to the message-stream session of `reply.ws`.
    ///
    /// # Errors
    /// No obd, no human token, or a refusal by obd.
    pub(crate) fn answer_prompt(&self, reply: &PromptReply) -> Result<(), String> {
        let daemon = self.daemon.as_ref().ok_or_else(no_daemon)?;
        if daemon.is_down() {
            return Err(DOWN.to_owned());
        }
        let token = self
            .human_token()
            .ok_or("no human token: only a person's window may decide")?;

        daemon
            .post_human(
                &format!("/chat/{}/command", reply.ws),
                (TOKEN_HEADER, &token),
                &reply.body.to_string(),
            )
            .map_err(|error| error.to_string())
    }

    /// # Errors
    /// No obd, no token for a decision, a refusal by obd, or a failed action.
    pub(crate) fn post(&mut self, call: &ActionCall) -> Result<(), String> {
        self.prepare(call)?.send()
    }

    pub(crate) fn prepare(&mut self, call: &ActionCall) -> Result<Pending, String> {
        if self.daemon.as_ref().is_some_and(Daemon::is_down) {
            return Err(DOWN.to_owned());
        }
        let action = call.action;
        let human_token = if action.needs_human() {
            Some(
                self.human_token()
                    .ok_or("no human token: only a person's window may decide")?,
            )
        } else {
            None
        };
        self.sent = self.sent.saturating_add(1);
        // A proposal id can come round again, and the daemon would answer it from the earlier decision.
        // Every ship press is its own request: a shared key would answer later ones from the first.
        let repeats = !matches!(
            action,
            Action::RepoAdd
                | Action::SettingsSave
                | Action::Override
                | Action::ProposalDecide
                | Action::ProposalApply
                | Action::ProposalReject
                | Action::ShipRequest
                | Action::InboxRetry
                | Action::PrMerge
                | Action::PrAuto
                | Action::BindingRun
                | Action::CheckMove
                | Action::CheckKill
                | Action::CheckAgain
                | Action::ReviewAsk
                | Action::ReviewDraft
                | Action::ReviewSummary
                | Action::ReviewToggle
                | Action::ReviewSend
                | Action::ReviewDismiss
                | Action::ThreadReply
                | Action::ThreadResolve
                | Action::PendingComment
                | Action::PendingSubmit
                | Action::FindingDecide
                | Action::ArmadaPause
                | Action::ArmadaResume
                | Action::ArmadaRetry
                | Action::ArmadaFocus
                | Action::ArmadaPriority
                | Action::ArmadaRm
                | Action::LoopStart
                | Action::LoopStop
                | Action::Block
                | Action::Add
                | Action::AdminStart
                | Action::LocalReviewClear
                | Action::FixMain
                | Action::AgentStop
                | Action::FinishedRestart
        );
        let key = if action.needs_human() && repeats {
            decision_key(call)
        } else {
            format!("gui-{}-{}", self.session, self.sent)
        };
        let request = Request {
            version: SCHEMA_VERSION,
            action: action.name().to_owned(),
            args: call.args.clone(),
            idempotency_key: key,
            client_id: format!("gui-{}", self.session),
            human_token,
            cwd: None,
            env: BTreeMap::new(),
        };
        let body = serde_json::to_string(&request).map_err(|error| error.to_string())?;
        let daemon = self.daemon.clone().ok_or_else(no_daemon)?;
        let pending = Pending { daemon, body };

        Ok(if action == Action::BindingRun {
            pending.within(BINDING_WAIT)
        } else if matches!(action, Action::ReviewSend | Action::ReviewDismiss) {
            pending.within(REVIEW_WAIT)
        } else {
            pending
        })
    }
}

pub(crate) struct Pending {
    daemon: Daemon,
    body: String,
}

impl Pending {
    pub(crate) fn within(mut self, limit: Duration) -> Self {
        self.daemon = self.daemon.within(limit);
        self
    }

    pub(crate) fn send(self) -> Result<(), String> {
        self.run().map(drop)
    }

    pub(crate) fn run(self) -> Result<String, String> {
        let Self { daemon, body } = self;
        let reply = daemon.call_with("POST", ROUTE, &body).map_err(|error| {
            format!("{error} (actions come from the server, started with --action-arg)")
        })?;
        if reply.status != 200 {
            return Err(serde_json::from_str::<Value>(&reply.body)
                .ok()
                .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| {
                    format!("Server answered {}: {}", reply.status, reply.body.trim())
                }));
        }
        let reply: Response = serde_json::from_str(&reply.body)
            .map_err(|_unparsed| format!("Server answered {}", reply.body.trim()))?;
        if reply.status == Status::Ok {
            return Ok(reply.output.trim().to_owned());
        }
        if reply.status == Status::Running {
            return Err("the same decision is still running from another window".to_owned());
        }

        let error = match reply.error.trim() {
            "" => "Action failed: server gave no error",
            error => error,
        };
        Err(crate::armadas::failed(error, &reply.output))
    }
}

pub(crate) fn run_off_thread(
    actions: &Mutex<Actions>,
    call: &ActionCall,
) -> Result<String, String> {
    let pending = actions.lock().map_or_else(
        |_| Err("Actions unavailable: action state lock failed".to_owned()),
        |mut actions| actions.prepare(call),
    )?;
    if matches!(
        call.action,
        Action::Start
            | Action::New
            | Action::Block
            | Action::Add
            | Action::AdminStart
            | Action::FixMain
            | Action::FinishedRestart
            | Action::ArmadaRm
            | Action::RepoAdd
            | Action::RequestApprove
    ) {
        pending.within(START_WAIT).run()
    } else {
        pending.run()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::Arc;

    use ob_gui_views::{Verdict, proposal_decide_call, send_call};
    use pretty_assertions::assert_eq;

    use super::*;

    fn read_body(stream: &mut UnixStream) -> String {
        let mut raw = Vec::new();
        let mut byte = [0_u8; 1];
        while !raw.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|count| count == 1) {
            raw.extend_from_slice(&byte);
        }
        let head = String::from_utf8_lossy(&raw).into_owned();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .and_then(|text| text.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0_u8; length];
        stream.read_exact(&mut body).unwrap_or_default();

        String::from_utf8_lossy(&body).into_owned()
    }

    fn answer(mut stream: UnixStream, noted: &Mutex<Vec<Value>>, reply: &str) {
        let body = read_body(&mut stream);
        if let Ok(value) = serde_json::from_str(&body) {
            noted.lock().expect("lock").push(value);
        }
        stream
            .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{reply}").as_bytes())
            .unwrap_or_default();
    }

    fn fake_obd(dir: &std::path::Path, reply: &'static str) -> (Daemon, Arc<Mutex<Vec<Value>>>) {
        std::fs::create_dir_all(dir).expect("dir");
        let sock = dir.join("obd.sock");
        let listener = UnixListener::bind(&sock).expect("binds");
        let posted = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&posted);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &noted, reply);
            }
        });

        (Daemon::new(sock, Duration::from_secs(2)), posted)
    }

    fn window(dir: &std::path::Path, daemon: &Daemon) -> Actions {
        Actions::new(dir.to_owned(), Some(daemon.clone()))
    }

    const OK: &str = "{\"id\":\"act-1\",\"status\":\"ok\"}";

    #[test]
    fn a_down_server_refuses_before_anything_is_sent() {
        let daemon = Daemon::new("/nonexistent.sock".into(), Duration::from_secs(2));
        let mut actions = Actions::new("/nonexistent".into(), Some(daemon.clone()));
        daemon.set_down(true);

        assert_eq!(
            actions.post(&send_call("ws1", "hi")),
            Err("server disconnected".to_owned())
        );
    }

    #[test]
    fn a_noted_denial_is_not_answered_by_an_earlier_one() {
        let denial = |note: Option<&str>| {
            let mut args = serde_json::Map::new();
            args.insert("id".to_owned(), "ab".into());
            args.insert("digest".to_owned(), "d1".into());
            if let Some(note) = note {
                args.insert("note".to_owned(), note.into());
            }
            decision_key(&ActionCall {
                action: Action::RequestDeny,
                args,
            })
        };

        assert_eq!(denial(None), "ab:d1:deny");
        assert_ne!(denial(Some("use rg")), denial(None));
        assert_ne!(denial(Some("use rg")), denial(Some("use fd")));
    }

    #[test]
    fn a_plain_call_carries_no_token_and_each_post_has_its_own_key() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-plain-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        let mut actions = window(&dir, &daemon);

        let first = actions.post(&send_call("ws1", "hello"));
        let second = actions.post(&send_call("ws1", "hello"));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!((first, second), (Ok(()), Ok(())));
        assert_eq!(
            sent.iter()
                .map(|body| (body["action"].clone(), body["humanToken"].clone()))
                .collect::<Vec<_>>(),
            vec![
                (Value::from("send"), Value::Null),
                (Value::from("send"), Value::Null)
            ]
        );
        assert_ne!(sent[0]["idempotencyKey"], sent[1]["idempotencyKey"]);
    }

    #[test]
    fn each_save_and_register_press_has_its_own_key() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-save-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let [save, add] = [Action::SettingsSave, Action::RepoAdd].map(|action| ActionCall {
            action,
            args: serde_json::Map::new(),
        });

        let mut gui = window(&dir, &daemon);
        let results = [&save, &save, &add, &add].map(|call| gui.post(call));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(results, [Ok(()), Ok(()), Ok(()), Ok(())]);
        assert_ne!(sent[0]["idempotencyKey"], sent[1]["idempotencyKey"]);
        assert_ne!(sent[2]["idempotencyKey"], sent[3]["idempotencyKey"]);
    }

    #[test]
    fn each_merge_press_has_its_own_key_and_carries_the_token() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-merge-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let call = ActionCall {
            action: Action::PrMerge,
            args: [("ref", "acme/app#7"), ("head", "abc123")]
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Value::from(value)))
                .collect(),
        };

        let bound = ActionCall {
            action: Action::BindingRun,
            args: [("key", "N"), ("digest", "5f2c1a"), ("id", "7")]
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Value::from(value)))
                .collect(),
        };

        let mut gui = window(&dir, &daemon);
        let results = [&call, &call, &bound, &bound].map(|call| gui.post(call));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(results, [Ok(()), Ok(()), Ok(()), Ok(())]);
        assert_ne!(sent[0]["idempotencyKey"], sent[1]["idempotencyKey"]);
        assert_ne!(sent[2]["idempotencyKey"], sent[3]["idempotencyKey"]);
        assert!(sent.iter().all(|body| body["humanToken"] == "s3cret"));
    }

    #[test]
    fn each_armada_press_has_its_own_key() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-armada-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let call = |action| ActionCall {
            action,
            args: std::iter::once(("name".to_owned(), Value::from("night"))).collect(),
        };
        let presses = [
            Action::ArmadaPause,
            Action::ArmadaResume,
            Action::ArmadaPause,
            Action::ArmadaRetry,
            Action::ArmadaFocus,
            Action::ArmadaFocus,
            Action::ArmadaPriority,
            Action::ArmadaPriority,
            Action::LoopStop,
            Action::LoopStart,
            Action::LoopStop,
        ]
        .map(call);

        let mut gui = window(&dir, &daemon);
        let results = presses.map(|press| gui.post(&press));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(results, [const { Ok(()) }; 11]);
        let keys: std::collections::BTreeSet<String> = sent
            .iter()
            .map(|body| body["idempotencyKey"].to_string())
            .collect();
        assert_eq!(keys.len(), 11);
    }

    #[test]
    fn each_proposal_decision_has_its_own_key_and_carries_the_token() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-human-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let call = proposal_decide_call("ws1", 3, 2, &Verdict::Approve);

        let (mut gui, mut other) = (window(&dir, &daemon), window(&dir, &daemon));
        let results = [gui.post(&call), gui.post(&call), other.post(&call)];

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(results, [Ok(()), Ok(()), Ok(())]);
        let keys: std::collections::BTreeSet<String> = sent
            .iter()
            .map(|body| body["idempotencyKey"].to_string())
            .collect();
        assert_eq!(keys.len(), 3);
        assert!(sent.iter().all(|body| body["humanToken"] == "s3cret"));
    }

    #[test]
    fn a_stub_decision_never_carries_the_token_of_the_root() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-stub-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let mut actions = window(&dir, &daemon);
        actions.use_stub();

        let result = actions.post(&proposal_decide_call("ws1", 3, 2, &Verdict::Approve));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            (result, &sent[0]["humanToken"]),
            (Ok(()), &Value::from("stub"))
        );
    }

    #[test]
    fn a_rule_change_can_be_rejected_after_a_failed_apply() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-rule-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let call = |action| ActionCall {
            action,
            args: [("id", "ab12"), ("digest", "d1")]
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Value::from(value)))
                .collect(),
        };
        let presses = [
            Action::ProposalApply,
            Action::ProposalApply,
            Action::ProposalReject,
        ]
        .map(call);

        let mut gui = window(&dir, &daemon);
        let results = presses.map(|press| gui.post(&press));

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(results, [const { Ok(()) }; 3]);
        let keys: std::collections::BTreeSet<String> = sent
            .iter()
            .map(|body| body["idempotencyKey"].to_string())
            .collect();
        assert_eq!(keys.len(), 3);
    }

    #[test]
    fn a_request_decision_is_keyed_as_the_terminal_frontend_keys_it() {
        let call = |action: Action, workspace: bool| {
            let mut args = serde_json::Map::new();
            args.insert("id".to_owned(), Value::from("ab12"));
            args.insert("digest".to_owned(), Value::from("d1"));
            if workspace {
                args.insert("workspace".to_owned(), Value::Bool(true));
            }
            decision_key(&ActionCall { action, args })
        };

        assert_eq!(
            [
                call(Action::RequestApprove, false),
                call(Action::RequestApprove, true),
                call(Action::RequestDeny, false),
            ],
            [
                "ab12:d1:once".to_owned(),
                "ab12:d1:workspace".to_owned(),
                "ab12:d1:deny".to_owned(),
            ]
        );
    }

    #[test]
    fn an_action_still_running_for_the_same_key_is_not_a_failure() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-run-{}", std::process::id()));
        let (daemon, _posted) = fake_obd(&dir, "{\"id\":\"act-1\",\"status\":\"running\"}");
        std::fs::create_dir_all(dir.join(META)).expect("meta");
        std::fs::write(dir.join(META).join(HUMAN_TOKEN_FILE), "s3cret").expect("token");
        let mut actions = window(&dir, &daemon);

        let posted = actions.post(&proposal_decide_call("ws1", 3, 2, &Verdict::Approve));

        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            posted,
            Err("the same decision is still running from another window".to_owned())
        );
    }

    #[test]
    fn a_decision_without_a_token_is_not_posted_and_a_refusal_is_the_error() {
        let dir = PathBuf::from("/tmp").join(format!("obg-act-none-{}", std::process::id()));
        let (daemon, posted) = fake_obd(
            &dir,
            "{\"id\":\"act-1\",\"status\":\"failed\",\"error\":\"request is gone\\n\"}",
        );
        let mut actions = window(&dir, &daemon);
        let denied = actions.post(&proposal_decide_call("ws1", 3, 2, &Verdict::Deny));
        let failed = actions.post(&send_call("ws1", "hi"));
        let none = posted.lock().expect("lock").len();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (denied, failed, none),
            (
                Err("no human token: only a person's window may decide".to_owned()),
                Err("request is gone".to_owned()),
                1
            )
        );
    }
}
