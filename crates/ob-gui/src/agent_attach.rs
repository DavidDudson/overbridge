//! The server owns the workspace's agent session: the window attaches and never starts its own `claude`.
//!
//! `POST /agent/ensure/<ws>` starts the session when it is not running and answers
//! `{"id": "<session id>", "session": "<claude session id>"}` (`session` once the agent has recorded one).

use ob_gui_views::FetchError;
use serde::Deserialize;

use crate::daemon::Daemon;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct AgentSession {
    pub(crate) id: String,
    /// For the resume line; none until the agent records one.
    #[serde(default)]
    pub(crate) session: Option<String>,
}

/// One path segment of letters, digits, `-`, `_` and `.`.
fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | '.'))
}

pub(crate) fn ensure(daemon: &Daemon, ws: &str) -> Result<AgentSession, String> {
    ensure_with(daemon, ws, "")
}

/// As [`ensure`], with an agent that has to start resuming the workspace's conversation.
pub(crate) fn resume(daemon: &Daemon, ws: &str) -> Result<AgentSession, String> {
    ensure_with(daemon, ws, r#"{"resume":true}"#)
}

fn ensure_with(daemon: &Daemon, ws: &str, body: &str) -> Result<AgentSession, String> {
    let reply = daemon
        .call_with("POST", &format!("/agent/ensure/{ws}"), body)
        .map_err(|error: FetchError| error.to_string())?;
    if reply.status != 200 {
        let why = serde_json::from_str::<serde_json::Value>(&reply.body)
            .ok()
            .and_then(|body| body.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("status {}", reply.status));

        return Err(format!("the server has no agent session for {ws}: {why}"));
    }
    let agent: AgentSession = serde_json::from_str(&reply.body)
        .map_err(|error| format!("the server's agent reply: {error}"))?;

    plain(&agent.id)
        .then_some(agent)
        .ok_or_else(|| "the server named a session id that is not plain".to_owned())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::time::Duration;

    use pretty_assertions::assert_eq;

    use super::*;

    fn answer_each(
        replies: Vec<&'static str>,
        sock: &Path,
    ) -> std::thread::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(sock).expect("binds");
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().expect("accepts");
                let mut line = String::new();
                BufReader::new(stream.try_clone().expect("clones"))
                    .read_line(&mut line)
                    .expect("reads");
                seen.push(line.trim().to_owned());
                stream.write_all(reply.as_bytes()).expect("writes");
            }
            seen
        })
    }

    #[test]
    fn the_server_names_the_session_and_a_refusal_or_a_bad_id_is_an_error() {
        let dir =
            std::path::PathBuf::from("/tmp").join(format!("obg-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let sock = dir.join("s.sock");
        let server = answer_each(
            vec![
                "HTTP/1.0 200 OK\r\n\r\n{\"id\":\"agent-w1\",\"session\":\"3f2a-91_b\"}",
                "HTTP/1.0 200 OK\r\n\r\n{\"id\":\"agent-w1\"}",
                "HTTP/1.0 404 Not Found\r\n\r\n{\"error\":\"no workspace w9\"}",
                "HTTP/1.0 200 OK\r\n\r\n{\"id\":\"../x\"}",
            ],
            &sock,
        );
        let daemon = Daemon::new(sock, Duration::from_secs(2));

        let got: Vec<_> = ["w1", "w1", "w9", "w1"]
            .iter()
            .map(|ws| ensure(&daemon, ws))
            .collect();

        assert_eq!(
            got,
            [
                Ok(AgentSession {
                    id: "agent-w1".to_owned(),
                    session: Some("3f2a-91_b".to_owned())
                }),
                Ok(AgentSession {
                    id: "agent-w1".to_owned(),
                    session: None
                }),
                Err("the server has no agent session for w9: no workspace w9".to_owned()),
                Err("the server named a session id that is not plain".to_owned()),
            ]
        );
        assert_eq!(
            server.join().expect("server")[..2],
            [
                "POST /agent/ensure/w1 HTTP/1.1",
                "POST /agent/ensure/w1 HTTP/1.1"
            ]
        );
        std::fs::remove_dir_all(&dir).expect("cleans up");
    }
}
