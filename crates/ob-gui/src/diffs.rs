//! The diff panes of the window: one per workspace, read from obd's `GET /view/diff/<ws>` on first use. A hunk action is the
//! `diff-patch` action posted to obd, which owns every git mutation; the pane keeps only its cursor and mode.

use std::collections::HashMap;
use std::path::PathBuf;

use ob_action::{Action, DiffView, ROUTE, Request, Response, SCHEMA_VERSION, Status};
use ob_diff::{FileDiff, FileStatus, parse_diff};
use ob_gui_api::Theme;
use ob_gui_diff::PatchAction;
use ob_gui_diff_gpui::{DiffConfig, DiffPane};
use ob_gui_views::Fetch as _;

use crate::daemon::Daemon;

/// The files of a diff, each with the repo folder it came from.
pub(crate) type Loaded = Vec<(PathBuf, FileDiff)>;

/// What a read of one workspace's diff needs, so a background thread can do it without the shell.
#[derive(Debug, Clone)]
pub(crate) struct Loader {
    daemon: Option<Daemon>,
    root: PathBuf,
    ws: String,
}

fn no_daemon() -> String {
    "no obd socket: the diff is served by obd".to_owned()
}

impl Loader {
    /// The files changed in every repo folder of the workspace, each with the folder its path is relative to.
    pub(crate) fn load(&self) -> Result<Loaded, String> {
        let daemon = self.daemon.as_ref().ok_or_else(no_daemon)?;
        let body = daemon
            .get(&format!("/view/diff/{}", self.ws))
            .map_err(|error| hinted(&error))?;
        let view: DiffView = serde_json::from_str(&body).map_err(|error| error.to_string())?;
        let mut files = Vec::new();
        for repo in view.repos {
            let dir = self.root.join(&self.ws).join(&repo.repo);
            let parsed = parse_diff(&repo.diff).map_err(|error| error.to_string())?;
            files.extend(parsed.into_iter().map(|file| (dir.clone(), file)));
        }
        Ok(files)
    }
}

/// An obd error with where to look when obd does not host the action API, which is how a daemon without it answers.
fn hinted(error: &impl std::fmt::Display) -> String {
    format!("{error} (the diff comes from obd, started with --action-arg)")
}

const fn kind_of(action: PatchAction) -> &'static str {
    match action {
        PatchAction::Stage => "stage",
        PatchAction::Unstage => "unstage",
        PatchAction::Revert => "revert",
    }
}

pub(crate) struct Diffs {
    root: PathBuf,
    theme: Theme,
    daemon: Option<Daemon>,
    panes: HashMap<String, DiffPane>,
    /// The repo folder of each file of a workspace's diff, in the pane's file order.
    folders: HashMap<String, Vec<PathBuf>>,
    /// Actions sent so far: part of each idempotency key.
    sent: u64,
    /// Names this window among the ones that ran before it, so a reused pid does not repeat a key.
    session: String,
}

impl Diffs {
    pub(crate) fn new(root: PathBuf, theme: Theme, daemon: Option<Daemon>) -> Self {
        Self {
            root,
            theme,
            daemon,
            panes: HashMap::new(),
            folders: HashMap::new(),
            sent: 0,
            session: format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_nanos())
            ),
        }
    }

    /// A reader of the diff of `workspace` that can run off the UI thread.
    pub(crate) fn loader(&self, workspace: &str) -> Loader {
        Loader {
            daemon: self.daemon.clone(),
            root: self.root.clone(),
            ws: workspace.to_owned(),
        }
    }

    fn files_of(&mut self, workspace: &str) -> Result<Vec<FileDiff>, String> {
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) =
            self.loader(workspace).load()?.into_iter().unzip();
        self.folders.insert(workspace.to_owned(), folders);
        Ok(files)
    }

    /// The pane of `workspace`, reloading its files each time it is asked to open.
    pub(crate) fn open(&mut self, workspace: &str) -> Result<&mut DiffPane, String> {
        let files = self.files_of(workspace)?;
        let pane = self.panes.entry(workspace.to_owned()).or_insert_with(|| {
            DiffPane::new(Vec::new(), self.theme.clone(), DiffConfig::default())
        });
        pane.set_files(files);
        Ok(pane)
    }

    /// Shows a diff read by [`Loader::load`] off the UI thread; a pane that follows moves to the first file that
    /// changed. True when the pane's diff changed.
    pub(crate) fn install(&mut self, workspace: &str, loaded: Loaded) -> bool {
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) = loaded.into_iter().unzip();
        self.folders.insert(workspace.to_owned(), folders);
        self.panes
            .get_mut(workspace)
            .is_some_and(|pane| pane.refresh(files))
    }

    /// The path on disk of file number `file` of the workspace's diff.
    pub(crate) fn file_path(&self, workspace: &str, file: usize) -> Option<PathBuf> {
        let folder = self.folders.get(workspace)?.get(file)?;
        let diff = self.panes.get(workspace)?.state().files().get(file)?;
        if diff.status == FileStatus::Deleted {
            return None;
        }
        Some(folder.join(&diff.path))
    }

    /// Sends the one-hunk `patch` of the file under the pane's cursor to obd as `diff.patch`, then reads the diff again and
    /// keeps the cursor on that file.
    pub(crate) fn apply(
        &mut self,
        workspace: &str,
        action: PatchAction,
        patch: &str,
    ) -> Result<(), String> {
        let repo = self
            .panes
            .get(workspace)
            .and_then(|pane| pane.state().current_file())
            .zip(self.folders.get(workspace))
            .and_then(|(file, folders)| folders.get(file))
            .and_then(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or("no file under the cursor")?;
        let args: serde_json::Map<String, serde_json::Value> = [
            ("workspace", workspace),
            ("repo", repo.as_str()),
            ("kind", kind_of(action)),
            ("patch", patch),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), serde_json::Value::String(value.to_owned())))
        .collect();
        self.sent = self.sent.saturating_add(1);
        let request = Request {
            version: SCHEMA_VERSION,
            action: Action::DiffPatch.name().to_owned(),
            args,
            idempotency_key: format!("gui-{}-{}", self.session, self.sent),
            client_id: format!("gui-{}", self.session),
            human_token: None,
            cwd: None,
            env: std::collections::BTreeMap::new(),
        };
        let body = serde_json::to_string(&request).map_err(|error| error.to_string())?;
        let daemon = self.daemon.as_ref().ok_or_else(no_daemon)?;
        let reply = daemon
            .call_with("POST", ROUTE, &body)
            .map_err(|error| hinted(&error))?;
        if reply.status != 200 {
            return Err(serde_json::from_str::<serde_json::Value>(&reply.body)
                .ok()
                .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
                .unwrap_or_else(|| {
                    format!("obd answered {}: {}", reply.status, reply.body.trim())
                }));
        }
        let reply: Response = serde_json::from_str(&reply.body)
            .map_err(|_unparsed| format!("obd answered {}", reply.body.trim()))?;
        if reply.status != Status::Ok {
            return Err(if reply.error.trim().is_empty() {
                "the action did not go through".to_owned()
            } else {
                reply.error.trim().to_owned()
            });
        }
        let files = self.files_of(workspace)?;
        let pane = self.panes.get_mut(workspace).ok_or("no diff pane")?;
        pane.refresh_in_place(files);
        Ok(())
    }

    /// The pane of `workspace` once opened.
    pub(crate) fn get(&mut self, workspace: &str) -> Option<&mut DiffPane> {
        self.panes.get_mut(workspace)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::{Arc, Mutex};

    use ob_gui_api::Pane as _;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n";

    /// Reads one request: its head and body.
    fn read_request(stream: &mut UnixStream) -> (String, String) {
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

        (head, String::from_utf8_lossy(&body).into_owned())
    }

    /// Answers one connection: the diff for a read, `reply` for an action, whose body is noted.
    fn answer(mut stream: UnixStream, noted: &Mutex<Vec<String>>, reply: &str) {
        let (head, body) = read_request(&mut stream);
        let text = if head.starts_with("GET /view/diff/work") {
            let diff = serde_json::json!(DIFF);
            format!("{{\"repos\":[{{\"repo\":\"repo\",\"diff\":{diff}}}]}}")
        } else {
            noted.lock().expect("lock").push(body);
            reply.to_owned()
        };
        stream
            .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{text}").as_bytes())
            .unwrap_or_default();
    }

    /// An obd that serves one diff and answers every action with `reply`, noting the bodies it was sent.
    fn fake_obd(sock: PathBuf, reply: &'static str) -> Arc<Mutex<Vec<String>>> {
        let listener = UnixListener::bind(sock).expect("binds");
        let posted = Arc::new(Mutex::new(Vec::new()));
        let noted = Arc::clone(&posted);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &noted, reply);
            }
        });
        posted
    }

    fn open_on_hunk(diffs: &mut Diffs) -> String {
        let pane = diffs.open("work").expect("opens");
        pane.key(&ob_gui_api::Key {
            name: "n".to_owned(),
            modifiers: ob_gui_api::Modifiers::NONE,
        });
        pane.state()
            .cursor_hunk_patch()
            .expect("a hunk under the cursor")
    }

    fn diffs_on(dir: &std::path::Path, reply: &'static str) -> (Diffs, Arc<Mutex<Vec<String>>>) {
        std::fs::create_dir_all(dir).expect("dir");
        let sock = dir.join("obd.sock");
        let posted = fake_obd(sock.clone(), reply);
        let daemon = Daemon::new(sock, std::time::Duration::from_secs(2));
        (
            Diffs::new(dir.to_owned(), Theme::darcula(), Some(daemon)),
            posted,
        )
    }

    #[test]
    fn a_hunk_action_is_posted_to_obd_with_the_repo_of_the_file_and_the_diff_is_read_again() {
        let dir = PathBuf::from("/tmp").join(format!("obg-diffs-{}", std::process::id()));
        let (mut diffs, posted) = diffs_on(&dir, "{\"id\":\"act-1\",\"status\":\"ok\"}");
        let patch = open_on_hunk(&mut diffs);
        let applied = diffs.apply("work", PatchAction::Stage, &patch);
        let sent: Vec<serde_json::Value> = posted
            .lock()
            .expect("lock")
            .iter()
            .filter_map(|body| serde_json::from_str(body).ok())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(applied, Ok(()));
        assert_eq!(
            sent.first().map(|body| (
                &body["action"],
                &body["args"]["repo"],
                &body["args"]["kind"],
                &body["version"]
            )),
            Some((
                &serde_json::json!("diff-patch"),
                &serde_json::json!("repo"),
                &serde_json::json!("stage"),
                &serde_json::json!(1)
            ))
        );
    }

    #[test]
    fn a_refusal_from_obd_is_the_error_and_no_socket_says_obd_serves_the_diff() {
        let dir = PathBuf::from("/tmp").join(format!("obg-refused-{}", std::process::id()));
        let (mut diffs, _posted) = diffs_on(
            &dir,
            "{\"id\":\"act-1\",\"status\":\"failed\",\"error\":\"git apply failed\\n\"}",
        );
        let patch = open_on_hunk(&mut diffs);
        let refused = diffs.apply("work", PatchAction::Revert, &patch);
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        let mut alone = Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
        assert_eq!(
            (refused, alone.open("w").err()),
            (Err("git apply failed".to_owned()), Some(no_daemon()))
        );
    }
}
