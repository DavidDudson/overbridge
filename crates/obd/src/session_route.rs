//! The `/session` routes of the agent session host, with no socket in sight.
//!
//! Which call a request is, the bodies, and the attach frames. A client reads
//! `GET /session/<id>/attach` as frames of `tag (1 byte) | length (u32 big endian) | payload`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bytes::Bytes;
use hyper::Method;
use ob_pty::{ExitInfo, Size, Spawn, error};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PREFIX: &str = "/session";

pub use ob_pty::frame::{TAG_EXIT, TAG_OUTPUT};

/// The largest request body: a spawn spec, or one paste of keystrokes.
pub const BODY_MAX: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Spawn,
    List,
    Attach(String),
    Input(String),
    Resize(String),
    Signal(String),
    Reap(String),
    /// `POST /session/workspace/<ws>/reap`: end every session of a workspace.
    ReapWorkspace(String),
}

#[must_use]
pub fn is_route(path: &str) -> bool {
    path.strip_prefix(PREFIX)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A session id is a workspace name or a tab name: no separators, so it can never leave the path
/// segment.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|item| item.is_ascii_alphanumeric() || matches!(item, '-' | '_' | '.'))
}

/// The call a request makes; none for a path under `/session` that names nothing.
#[must_use]
pub fn parse(method: &Method, path: &str) -> Option<Call> {
    if !is_route(path) {
        return None;
    }
    let rest = path.strip_prefix(PREFIX)?;
    let parts: Vec<&str> = rest.split('/').filter(|item| !item.is_empty()).collect();
    let owned = |id: &str| valid_id(id).then(|| id.to_owned());

    match (method.as_str(), parts.as_slice()) {
        ("GET", []) => Some(Call::List),
        ("POST", ["spawn"]) => Some(Call::Spawn),
        ("GET", [id, "attach"]) => owned(id).map(Call::Attach),
        ("POST", [id, "input"]) => owned(id).map(Call::Input),
        ("POST", [id, "resize"]) => owned(id).map(Call::Resize),
        ("POST", [id, "signal"]) => owned(id).map(Call::Signal),
        ("POST", ["workspace", ws, "reap"]) => owned(ws).map(Call::ReapWorkspace),
        ("POST", [id, "reap"]) => owned(id).map(Call::Reap),
        _ => None,
    }
}

/// One frame of the attach stream.
#[must_use]
pub fn frame(tag: u8, payload: &[u8]) -> Bytes {
    Bytes::from(ob_pty::frame::encode(tag, payload))
}

#[must_use]
pub fn exit_json(info: &ExitInfo) -> Value {
    json!({ "code": info.code, "signal": info.signal })
}

/// How a supervised session is started again after it exits.
///
/// A start's argv is `head + extra + tail`; the supervisor changes `extra` (`--continue`, a
/// relaunch prompt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Supervise {
    pub ws: String,
    pub meta: PathBuf,
    #[serde(default)]
    pub head: Vec<String>,
    #[serde(default)]
    pub extra: Vec<String>,
    #[serde(default)]
    pub tail: Vec<String>,
    /// The env names the launch settings set, dropped before a restart takes the current ones.
    #[serde(default, rename = "launchEnv", skip_serializing_if = "Vec::is_empty")]
    pub launch_env: Vec<String>,
    /// Each start is a new session, however the last one ended; only a stop keeps it down (an orchestration tab).
    #[serde(
        default,
        alias = "onRequest",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub fresh: bool,
    /// Started for a finished check or message, so a restart takes the `check-wake` launch settings too.
    #[serde(
        default,
        rename = "checkWake",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub check_wake: bool,
}

impl Supervise {
    /// The argv of a start whose changing part is `extra`.
    #[must_use]
    pub fn argv(&self, extra: &[String]) -> Vec<String> {
        self.head
            .iter()
            .chain(extra)
            .chain(&self.tail)
            .cloned()
            .collect()
    }
}

/// `POST /session/spawn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnBody {
    pub id: String,
    /// Used when the session is not supervised.
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub rows: Option<u16>,
    pub cols: Option<u16>,
    pub supervise: Option<Supervise>,
}

impl SpawnBody {
    #[must_use]
    pub fn size(&self) -> Size {
        let item = Size::default();

        Size {
            rows: self.rows.unwrap_or(item.rows),
            cols: self.cols.unwrap_or(item.cols),
        }
    }

    #[must_use]
    pub fn spec(&self) -> Spawn {
        Spawn {
            argv: self
                .supervise
                .as_ref()
                .map_or_else(|| self.argv.clone(), |text| text.argv(&text.extra)),
            env: self.env.clone(),
            cwd: self.cwd.clone(),
        }
    }
}

/// `POST /session/<id>/resize`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ResizeBody {
    pub rows: u16,
    pub cols: u16,
}

/// `POST /session/<id>/signal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignalName {
    Term,
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SignalBody {
    pub signal: SignalName,
}

/// The HTTP status of a failed call.
#[must_use]
pub const fn status_of(err: &error::Failure) -> u16 {
    match err {
        error::Failure::Unknown(_) => 404,
        error::Failure::Exists(_) | error::Failure::Ended | error::Failure::Controlled(_) => 409,
        error::Failure::Closing => 503,
        error::Failure::EmptyArgv => 400,
        error::Failure::Spawn { .. } | error::Failure::Io(_) => 500,
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::list("GET", "/session", Some(Call::List))]
    #[case::list_slash("GET", "/session/", Some(Call::List))]
    #[case::spawn("POST", "/session/spawn", Some(Call::Spawn))]
    #[case::attach("GET", "/session/ws-1/attach", Some(Call::Attach("ws-1".into())))]
    #[case::input("POST", "/session/a.b/input", Some(Call::Input("a.b".into())))]
    #[case::resize("POST", "/session/w/resize", Some(Call::Resize("w".into())))]
    #[case::signal("POST", "/session/w/signal", Some(Call::Signal("w".into())))]
    #[case::reap("POST", "/session/w/reap", Some(Call::Reap("w".into())))]
    #[case::reap_workspace("POST", "/session/workspace/w1/reap", Some(Call::ReapWorkspace("w1".into())))]
    #[case::wrong_method("GET", "/session/w/input", None)]
    #[case::bad_id("GET", "/session/a%2Fb/attach", None)]
    #[case::unknown_verb("POST", "/session/w/dance", None)]
    #[case::sibling_prefix("GET", "/sessions", None)]
    fn routes(#[case] method: &str, #[case] path: &str, #[case] want: Option<Call>) {
        let item = Method::from_bytes(method.as_bytes()).unwrap();

        assert_eq!(parse(&item, path), want);
    }

    #[test]
    fn a_supervised_spec_is_head_extra_tail() {
        let body: SpawnBody = serde_json::from_str(
            r#"{"id":"w","cwd":"/x","supervise":{"ws":"w","meta":"/m","head":["claude"],"extra":["--continue"],"tail":["--p","q"]}}"#,
        )
        .unwrap();

        assert_eq!(body.spec().argv, ["claude", "--continue", "--p", "q"]);
        assert_eq!(body.size(), Size { rows: 24, cols: 80 });
    }

    #[rstest]
    #[case(error::Failure::Unknown("w".into()), 404)]
    #[case(error::Failure::Exists("w".into()), 409)]
    #[case(error::Failure::Ended, 409)]
    #[case(error::Failure::Controlled("gui".into()), 409)]
    #[case(error::Failure::EmptyArgv, 400)]
    fn errors_map_to_statuses(#[case] err: error::Failure, #[case] status: u16) {
        assert_eq!(status_of(&err), status);
    }
}
