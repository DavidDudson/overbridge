//! The requests pane as the shell holds it: the pane, and what a confirmed decision needs to reach obd.
//!
//! No window type here. A decision is a [`Job`] the shell runs off the window's thread; its [`Done`] comes back to
//! [`RequestsHost::finish`], which shows why obd refused it and takes in the requests read afterwards.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_gui_api::{Key, KeyOutcome, Pane as _, Token};
use ob_gui_views::{ActionCall, FetchError, RequestsPane, ViewKey, ViewLine};

use crate::actions::Actions;
use crate::daemon::Daemon;
use crate::top_host::Prefetched;

/// A read, and a decision to post first when there is one: blocking, so it runs on a background thread.
pub(crate) struct Job {
    call: Option<ActionCall>,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
}

/// What a [`Job`] came to: why obd refused the decision, and the requests read after it.
pub(crate) struct Done {
    note: Option<String>,
    body: Result<String, FetchError>,
}

impl Job {
    pub(crate) fn run(self) -> Done {
        let note = self.call.and_then(|call| {
            self.actions.lock().map_or_else(
                |_| Some("actions are unavailable".to_owned()),
                |mut actions| actions.post(&call).err(),
            )
        });
        let body = self.daemon.as_ref().map_or_else(
            || Err(FetchError::Unavailable("no obd socket".to_owned())),
            |daemon| ob_gui_views::Fetch::get(daemon, &ViewKey::Requests.path()),
        );

        Done { note, body }
    }
}

/// The requests pane and the line the shell adds under it.
pub(crate) struct RequestsHost {
    pane: RequestsPane,
    actions: Arc<Mutex<Actions>>,
    daemon: Option<Daemon>,
    note: Option<String>,
}

impl RequestsHost {
    /// A pane that posts through `daemon`; `under_agent` is whether an agent runs this process.
    pub(crate) fn new(root: PathBuf, daemon: Option<Daemon>, under_agent: bool) -> Self {
        Self {
            pane: RequestsPane::new(under_agent),
            actions: Arc::new(Mutex::new(Actions::new(root, daemon.clone()))),
            daemon,
            note: None,
        }
    }

    /// A read of the requests with no decision, for when the pane opens.
    pub(crate) fn reader(&self) -> Job {
        Job {
            call: None,
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        }
    }

    /// Gives `key` to the pane; the job to run when the key confirmed a decision.
    pub(crate) fn key(&mut self, key: &Key) -> (KeyOutcome, Option<Job>) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        self.pane.set_now(now_ms);
        let outcome = self.pane.key(key);
        let job = self.pane.take_call().map(|call| Job {
            call: Some(call),
            actions: Arc::clone(&self.actions),
            daemon: self.daemon.clone(),
        });

        (outcome, job)
    }

    /// Takes in a read of the requests. Returns whether to redraw.
    pub(crate) fn apply(&mut self, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: ViewKey::Requests.path(),
            body,
        };

        self.pane.refresh(&fetch)
    }

    /// Takes in what a job came to.
    pub(crate) fn finish(&mut self, done: Done) {
        self.note = done.note;
        self.apply(done.body);
    }

    /// What to draw: the pane's lines and the reason obd refused the last decision.
    pub(crate) fn lines(&mut self) -> Vec<ViewLine> {
        let mut lines = self.pane.view();
        if let Some(note) = &self.note {
            lines.push(ViewLine::plain(format!("! {note}"), Token::Danger));
        }

        lines
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Duration;

    use ob_action::HUMAN_TOKEN_FILE;
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;

    const REQUESTS: &str = r#"{"rows":[{"id":"abcdef123456","ws":"ws1","argv":["rm","x"],"cwd":"/work","why":"clean","tainted":false,"taint":[],"createdAt":0,"expiresAt":99999999999999,"status":"pending","digest":"d1"}]}"#;
    const OK: &str = r#"{"id":"act-1","status":"ok"}"#;

    /// Reads one request: its first line, and its body when the headers name one.
    fn read_request(stream: &UnixStream) -> (String, Vec<u8>) {
        let mut reader = BufReader::new(stream.try_clone().expect("clones"));
        let mut head = String::new();
        reader.read_line(&mut head).expect("reads");
        let mut length = 0_usize;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("reads");
            if header.trim().is_empty() {
                break;
            }
            if let Some(text) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
                length = text.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0_u8; length];
        reader.read_exact(&mut body).expect("body");

        (head, body)
    }

    fn answer(mut stream: UnixStream, noted: &Mutex<Vec<Value>>, reply: &str) {
        let (head, body) = read_request(&stream);
        let text = if head.starts_with("POST") {
            if let Ok(value) = serde_json::from_slice(&body) {
                noted.lock().expect("lock").push(value);
            }
            reply
        } else {
            REQUESTS
        };
        stream
            .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{text}").as_bytes())
            .expect("writes");
    }

    /// An obd that answers the action with `reply` and serves `REQUESTS`, noting the action bodies it was sent.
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

    fn press(host: &mut RequestsHost, names: &[&str]) -> Option<Job> {
        names
            .iter()
            .filter_map(|name| {
                host.key(&Key {
                    name: (*name).to_owned(),
                    modifiers: Modifiers::NONE,
                })
                .1
            })
            .last()
    }

    #[test]
    fn a_confirmed_approval_is_posted_with_the_token_and_the_list_is_read_again() {
        let dir = PathBuf::from("/tmp").join(format!("obg-req-host-{}", std::process::id()));
        let (daemon, posted) = fake_obd(&dir, OK);
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret\n").expect("token");
        let mut host = RequestsHost::new(dir.clone(), Some(daemon), false);
        host.finish(host.reader().run());

        let job = press(&mut host, &["enter", "a", "y"]).expect("a confirmed decision is a job");
        host.finish(job.run());

        let sent = posted.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            sent.iter()
                .map(|body| (
                    body["action"].clone(),
                    body["args"]["id"].clone(),
                    body["args"]["digest"].clone(),
                    body["humanToken"].clone()
                ))
                .collect::<Vec<_>>(),
            vec![(
                Value::from("request-approve"),
                Value::from("abcdef123456"),
                Value::from("d1"),
                Value::from("s3cret")
            )]
        );
        assert_eq!(
            host.lines().first().map(ViewLine::text).as_deref(),
            Some("abcdef12 ws1  rm x")
        );
    }

    #[test]
    fn a_decision_obd_refuses_is_shown_under_the_list() {
        let dir = PathBuf::from("/tmp").join(format!("obg-req-host-no-{}", std::process::id()));
        let (daemon, _posted) = fake_obd(
            &dir,
            r#"{"id":"act-1","status":"failed","error":"request is gone"}"#,
        );
        std::fs::create_dir_all(dir.join(".overbridge")).expect("meta");
        std::fs::write(dir.join(".overbridge").join(HUMAN_TOKEN_FILE), "s3cret").expect("token");
        let mut host = RequestsHost::new(dir.clone(), Some(daemon), false);
        host.finish(host.reader().run());

        let job = press(&mut host, &["enter", "d", "y"]).expect("a job");
        host.finish(job.run());

        let shown = host.lines().last().map(ViewLine::text);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(shown.as_deref(), Some("! request is gone"));
    }
}
