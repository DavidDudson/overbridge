//! The diff panes of the window: one per workspace, read from obd's `GET /view/diff/<ws>` on first use. A hunk action is the
//! `diff-patch` action posted to obd, which owns every git mutation; the pane keeps only its cursor and mode.

use std::collections::HashMap;
use std::path::PathBuf;

use ob_action::{Action, DiffView, HeldMark, Scope, TurnSpan};
use ob_diff::{FileDiff, FileStatus, parse_diff};
use ob_gui_api::Theme;
use ob_gui_api::metrics::text;
use ob_gui_diff::{FileFocus, Findings, PatchAction, RepoSection};
use ob_gui_diff_gpui::{DiffConfig, DiffPane};
use ob_gui_views::{ActionCall, Fetch as _};
use ob_proto::gui::DiffNotes;

use crate::actions::Actions;
use crate::daemon::Daemon;

/// A diff as read: what it compares, and its files, each with the repo folder it came from.
#[derive(Debug)]
pub(crate) struct Loaded {
    scope: Scope,
    /// The turn the read named.
    at: Option<u64>,
    files: Vec<(PathBuf, FileDiff)>,
    /// What the noise analysis says of each file, in the same order.
    focus: Vec<Option<FileFocus>>,
    repos: Vec<RepoSection>,
    turn: Option<TurnSpan>,
    note: Option<String>,
    /// The review findings held for the workspace.
    held: Vec<HeldMark>,
}

/// What the analysis says of each parsed file of one repo; nothing for a repo it could not read.
fn focus_of(files: &[FileDiff], notes: Option<DiffNotes>) -> Vec<Option<FileFocus>> {
    let Some(notes) = notes else {
        return files.iter().map(|_file| None).collect();
    };
    let (context, relaxed_context) = (notes.context, notes.relaxed_context);
    let mut said = notes.files.into_iter();
    files
        .iter()
        .map(|file| {
            said.next()
                .filter(|note| note.path == file.path)
                .map(|note| FileFocus {
                    note,
                    context,
                    relaxed_context,
                })
        })
        .collect()
}

/// What a read says beside the folders its files came from.
struct Shown {
    files: Vec<FileDiff>,
    focus: Vec<Option<FileFocus>>,
    repos: Vec<RepoSection>,
    turn: Option<TurnSpan>,
    note: Option<String>,
    findings: Findings,
}

/// What a read of one workspace's diff needs, so a background thread can do it without the shell.
#[derive(Debug, Clone)]
pub(crate) struct Loader {
    scope: Scope,
    at: Option<u64>,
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
        let turn = self.at.map_or_else(String::new, |at| format!("&at={at}"));
        let body = daemon
            .get(&format!(
                "/view/diff/{}?scope={}{turn}",
                self.ws,
                self.scope.word()
            ))
            .map_err(|error| hinted(&error))?;
        let view: DiffView = serde_json::from_str(&body).map_err(|error| error.to_string())?;
        let mut files = Vec::new();
        let mut focus = Vec::new();
        let mut repos = Vec::new();
        for repo in view.repos {
            let dir = self.root.join(&self.ws).join(&repo.repo);
            let (parsed, error) = match parse_diff(&repo.diff) {
                Ok(parsed) => (parsed, repo.error),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            focus.extend(focus_of(&parsed, repo.notes));
            repos.push(RepoSection {
                name: repo.repo,
                error,
                files: parsed.len(),
            });
            files.extend(parsed.into_iter().map(|file| (dir.clone(), file)));
        }
        Ok(Loaded {
            scope: self.scope,
            at: self.at,
            files,
            focus,
            repos,
            turn: view.turn,
            note: view.note,
            held: view.held,
        })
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
    actions: Actions,
}

impl Diffs {
    pub(crate) fn new(root: PathBuf, theme: Theme, daemon: Option<Daemon>) -> Self {
        Self {
            actions: Actions::new(root.clone(), daemon.clone()),
            root,
            theme,
            daemon,
            panes: HashMap::new(),
            folders: HashMap::new(),
        }
    }

    /// Draws every pane with `theme`, those open and those opened from now on.
    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.panes
            .values_mut()
            .for_each(|pane| pane.set_theme(theme.clone()));
        self.theme = theme;
    }

    /// What the pane of `workspace` compares; the branch before it is first opened.
    pub(crate) fn scope(&self, workspace: &str) -> Scope {
        self.panes
            .get(workspace)
            .map_or(Scope::Branch, DiffPane::scope)
    }

    /// A reader of the diff of `workspace` that can run off the UI thread.
    pub(crate) fn loader(&self, workspace: &str) -> Loader {
        Loader {
            scope: self.scope(workspace),
            at: self.panes.get(workspace).and_then(DiffPane::pinned),
            daemon: self.daemon.clone(),
            root: self.root.clone(),
            ws: workspace.to_owned(),
        }
    }

    /// Keeps the folders of a diff read for `workspace` and hands back the rest of it.
    fn keep_folders(&mut self, workspace: &str, loaded: Loaded) -> Shown {
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) = loaded.files.into_iter().unzip();
        let repos = folders
            .iter()
            .filter_map(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        self.folders.insert(workspace.to_owned(), folders);
        Shown {
            findings: Findings::new(loaded.held).in_repos(repos),
            files,
            focus: loaded.focus,
            repos: loaded.repos,
            turn: loaded.turn,
            note: loaded.note,
        }
    }

    fn read(&mut self, workspace: &str) -> Result<Shown, String> {
        let loaded = self.loader(workspace).load()?;
        Ok(self.keep_folders(workspace, loaded))
    }

    /// The pane of `workspace`, reloading its files each time it is asked to open.
    pub(crate) fn open(&mut self, workspace: &str) -> Result<&mut DiffPane, String> {
        let shown = self.read(workspace)?;
        let pane = self
            .panes
            .entry(workspace.to_owned())
            .or_insert_with(|| DiffPane::new(Vec::new(), self.theme.clone(), pane_config()));
        pane.set_files(shown.files, shown.focus);
        pane.set_repos(shown.repos);
        pane.set_findings(shown.findings);
        pane.describe(shown.turn, shown.note);
        Ok(pane)
    }

    /// Reads the diff of `workspace` for `scope`, at the turn `at` names, and shows it. On a failed read the pane keeps
    /// what it shows.
    pub(crate) fn switch(
        &mut self,
        workspace: &str,
        scope: Scope,
        at: Option<u64>,
    ) -> Result<(), String> {
        let loader = Loader {
            scope,
            at,
            ..self.loader(workspace)
        };
        let shown = self.keep_folders(workspace, loader.load()?);
        let pane = self.panes.get_mut(workspace).ok_or("no diff pane")?;
        pane.show(scope, shown.files, shown.focus);
        pane.set_repos(shown.repos);
        pane.set_findings(shown.findings);
        pane.describe(shown.turn, shown.note);
        Ok(())
    }

    /// Shows the turn that began at `at` with the cursor on `path` of `repo`.
    pub(crate) fn show_turn(
        &mut self,
        workspace: &str,
        at: u64,
        (repo, path): (&str, &str),
    ) -> Result<(), String> {
        self.switch(workspace, Scope::Turn, Some(at))?;
        let folders = self.folders.get(workspace);
        let pane = self.panes.get_mut(workspace).ok_or("no diff pane")?;
        let found = pane
            .state()
            .files()
            .iter()
            .zip(folders.into_iter().flatten())
            .position(|(file, dir)| {
                file.path == path && dir.file_name().is_some_and(|name| name == repo)
            });
        if let Some(index) = found {
            pane.goto_file(index);
        }
        Ok(())
    }

    /// Shows a diff read by [`Loader::load`] off the UI thread; a pane that follows moves to the first file that
    /// changed. True when what the pane shows changed. A read for a scope or turn the pane has left is dropped.
    pub(crate) fn install(&mut self, workspace: &str, loaded: Loaded) -> bool {
        let pinned = self.panes.get(workspace).and_then(DiffPane::pinned);
        if (loaded.scope, loaded.at) != (self.scope(workspace), pinned) {
            return false;
        }
        let shown = self.keep_folders(workspace, loaded);
        self.panes.get_mut(workspace).is_some_and(|pane| {
            let described = pane.describe(shown.turn, shown.note);
            let moved = pane.refresh(shown.files, shown.focus);
            let regrouped = pane.set_repos(shown.repos);
            pane.set_findings(shown.findings) || moved || regrouped || described
        })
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
        self.actions.post(&ActionCall {
            action: Action::DiffPatch.name(),
            args,
        })?;
        let shown = self.read(workspace)?;
        let pane = self.panes.get_mut(workspace).ok_or("no diff pane")?;
        pane.describe(shown.turn, shown.note);
        pane.refresh_in_place(shown.files, shown.focus);
        pane.set_findings(shown.findings);
        Ok(())
    }

    /// The pane of `workspace` once opened.
    pub(crate) fn get(&mut self, workspace: &str) -> Option<&mut DiffPane> {
        self.panes.get_mut(workspace)
    }
}

/// The diff pane in the code style, with the bundled monospace face and ligatures on.
pub(crate) fn pane_config() -> DiffConfig {
    DiffConfig {
        font_family: crate::fonts::MONO.into(),
        font_size: f32::from(text::CODE.size),
        row_height: text::CODE.line_height,
        ligatures: true,
        ..DiffConfig::default()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::{Arc, Mutex};

    use ob_gui_api::Pane as _;
    use ob_gui_diff::ListRow;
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

    /// Answers one connection: the diff for a read, whose request line is noted, `reply` for an action, whose body is noted.
    fn answer(mut stream: UnixStream, noted: &Mutex<Vec<String>>, reply: &str) {
        let (head, body) = read_request(&mut stream);
        let text = if head.starts_with("GET /view/diff/work") {
            noted
                .lock()
                .expect("lock")
                .push(head.lines().next().unwrap_or_default().to_owned());
            let diff = serde_json::json!(DIFF);
            format!(
                "{{\"repos\":[{{\"repo\":\"repo\",\"diff\":{diff}}},{{\"repo\":\"sick\",\"diff\":\"\",\"error\":\"boom\"}}]}}"
            )
        } else if head.starts_with("GET /view/diff/held") {
            let diff = serde_json::json!(DIFF);
            format!(
                "{{\"held\":[{{\"repo\":\"repo\",\"file\":\"a.txt\",\"line\":2,\"severity\":\"nit\",\"keep\":true,\"summary\":\"s\"}}],\"repos\":[{{\"repo\":\"repo\",\"diff\":{diff}}}]}}"
            )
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
    fn the_diff_opens_on_the_branch_and_a_late_read_of_a_left_scope_is_dropped() {
        let dir = PathBuf::from("/tmp").join(format!("obg-scope-{}", std::process::id()));
        let (mut diffs, sent) = diffs_on(&dir, "{}");
        diffs.open("work").expect("opens");
        let late = diffs.loader("work").load().expect("reads");
        diffs
            .switch("work", Scope::Uncommitted, None)
            .expect("switches");
        let installed = diffs.install("work", late);
        let asked = sent.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (installed, diffs.scope("work"), asked),
            (
                false,
                Scope::Uncommitted,
                [
                    "GET /view/diff/work?scope=branch HTTP/1.0",
                    "GET /view/diff/work?scope=branch HTTP/1.0",
                    "GET /view/diff/work?scope=uncommitted HTTP/1.0",
                ]
                .map(str::to_owned)
                .to_vec()
            )
        );
    }

    #[test]
    fn the_file_list_heads_every_repo_of_the_read_with_its_failure() {
        let dir = PathBuf::from("/tmp").join(format!("obg-repos-{}", std::process::id()));
        let (mut diffs, _sent) = diffs_on(&dir, "{}");
        let rows = diffs.open("work").expect("opens").list();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        let headers: Vec<(String, usize, Option<String>)> = rows
            .into_iter()
            .filter_map(|row| match row {
                ListRow::Repo { name, files, error } => Some((name, files, error)),
                ListRow::File { .. } => None,
            })
            .collect();
        assert_eq!(
            headers,
            [
                ("repo".to_owned(), 1, None),
                ("sick".to_owned(), 0, Some("boom".to_owned())),
            ]
        );
    }

    #[test]
    fn a_pick_from_the_turns_panel_asks_for_that_turn() {
        let dir = PathBuf::from("/tmp").join(format!("obg-turn-{}", std::process::id()));
        let (mut diffs, sent) = diffs_on(&dir, "{}");
        diffs.open("work").expect("opens");
        let shown = diffs.show_turn("work", 1000, ("repo", "a.txt"));
        let asked = sent.lock().expect("lock").last().cloned();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (shown, asked.as_deref()),
            (
                Ok(()),
                Some("GET /view/diff/work?scope=turn&at=1000 HTTP/1.0")
            )
        );
    }

    #[test]
    fn the_findings_of_a_read_mark_the_file_of_their_repo() {
        let dir = PathBuf::from("/tmp").join(format!("obg-held-{}", std::process::id()));
        let (mut diffs, _posted) = diffs_on(&dir, "{}");
        let counts = diffs
            .open("held")
            .map(|pane| pane.state().findings().counts(0, "a.txt"));
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(counts, Ok((1, 0)));
    }

    #[test]
    fn a_theme_change_keeps_the_open_diff() {
        let dir = PathBuf::from("/tmp").join(format!("obg-recolour-{}", std::process::id()));
        let (mut diffs, _posted) = diffs_on(&dir, "{}");
        let before = open_on_hunk(&mut diffs);
        diffs.set_theme(Theme::builtin("daylight").expect("a built-in"));
        let after = diffs
            .get("work")
            .and_then(|pane| pane.state().cursor_hunk_patch());
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(after, Some(before));
    }

    #[test]
    fn the_diff_is_set_in_the_code_style_with_ligatures() {
        let config = pane_config();

        assert_eq!(
            (
                config.font_family.as_ref(),
                config.font_size,
                config.row_height,
                config.ligatures
            ),
            ("Fira Code", 13.0, 20, true)
        );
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
