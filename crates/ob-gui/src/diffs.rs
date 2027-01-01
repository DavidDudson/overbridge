//! One pane per workspace, read from obd's `GET /view/diff/<ws>` on first use. obd owns every git mutation: a hunk action is
//! the `diff-patch` action posted to it, and the pane keeps only its cursor and mode.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::Task;
use ob_action::{Action, DiffView, EditedFile, Edits, HeldMark, Scope, TurnSpan};
use ob_diff::{FileDiff, FileStatus, parse_diff};
use ob_gui_api::Theme;
use ob_gui_api::metrics::text;
use ob_gui_diff::{
    CodeRef, CommitRange, FileFocus, Findings, PatchAction, RepoSection, Risks, Trail,
};
use ob_gui_diff_gpui::{DiffConfig, DiffPane};
use ob_gui_views::{ActionCall, GuiViewsSection, send_call, with_notes};
use ob_proto::gui::{DiffNotes, Risk};

use crate::actions::{Actions, Pending};
use crate::daemon::Daemon;
use crate::recent::Recent;

#[derive(Debug)]
pub(crate) struct Loaded {
    scope: Scope,
    at: Option<u64>,
    commits: Option<CommitRange>,
    files: Vec<(PathBuf, FileDiff)>,
    /// In the same order as the files.
    focus: Vec<Option<FileFocus>>,
    repos: Vec<RepoSection>,
    turn: Option<TurnSpan>,
    note: Option<String>,
    held: Vec<HeldMark>,
    risks: Vec<Risk>,
    edits: Option<Edits>,
}

/// Nothing for a repo it could not read.
pub(crate) fn focus_of(files: &[FileDiff], notes: Option<DiffNotes>) -> Vec<Option<FileFocus>> {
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

fn trail_of(edits: Option<Edits>, files: &[(PathBuf, FileDiff)]) -> Trail {
    let Some(edits) = edits else {
        return Trail::default();
    };
    let place = |edited: &EditedFile| {
        files.iter().position(|(dir, file)| {
            file.path == edited.path
                && dir
                    .file_name()
                    .is_some_and(|name| name == edited.repo.as_str())
        })
    };
    Trail {
        seq: Some(edits.seq),
        latest: edits.latest.as_ref().and_then(place),
        recent: edits.recent.iter().filter_map(place).collect(),
    }
}

struct Shown {
    files: Vec<FileDiff>,
    focus: Vec<Option<FileFocus>>,
    repos: Vec<RepoSection>,
    turn: Option<TurnSpan>,
    note: Option<String>,
    findings: Findings,
    risks: Risks,
    trail: Trail,
}

/// So a background thread can read without the shell.
#[derive(Debug, Clone)]
pub(crate) struct Loader {
    scope: Scope,
    at: Option<u64>,
    /// Read in the commits scope alone.
    commits: Option<CommitRange>,
    daemon: Option<Daemon>,
    root: PathBuf,
    ws: String,
}

/// A patch to post and the read that follows it, so a background thread can do both.
pub(crate) struct PatchJob {
    post: Pending,
    loader: Loader,
}

pub(crate) struct Patched {
    posted: Result<(), String>,
    read: Result<Loaded, String>,
}

impl PatchJob {
    /// A refused post reads too: the hunk was built from a diff that may have moved on.
    pub(crate) fn run(self) -> Patched {
        let posted = self.post.send();
        Patched {
            posted,
            read: self.loader.load(),
        }
    }
}

fn no_daemon() -> String {
    "No server: cannot load the diff".to_owned()
}

impl Loader {
    pub(crate) const fn scope(&self) -> Scope {
        self.scope
    }

    /// Each file comes with the folder its path is relative to.
    pub(crate) fn load(&self) -> Result<Loaded, String> {
        let daemon = self.daemon.as_ref().ok_or_else(no_daemon)?;
        let turn = self.at.map_or_else(String::new, |at| format!("&at={at}"));
        let range = self.commits.as_ref();
        let between = range.map_or_else(String::new, |range| {
            format!("&repo={}&from={}&to={}", range.repo, range.from, range.to)
        });
        let view: DiffView = daemon
            .view(&format!(
                "/view/diff/{}?scope={}{turn}{between}",
                self.ws,
                self.scope.word()
            ))
            .map_err(|error| hinted(&error))?;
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
                head: None,
                index: repo.index,
            });
            files.extend(parsed.into_iter().map(|file| (dir.clone(), file)));
        }
        Ok(Loaded {
            scope: self.scope,
            at: self.at,
            commits: self.commits.clone(),
            files,
            focus,
            repos,
            turn: view.turn,
            // says which commits these are, where no choice of the header does
            note: view.note.or_else(|| {
                let short = |rev: &str| rev.chars().take(8).collect::<String>();
                range.map(|range| format!("Commits {}..{}", short(&range.from), short(&range.to)))
            }),
            held: view.held,
            risks: view.risks,
            edits: view.edits,
        })
    }
}

/// A daemon that does not host the action API answers with an error, so say where to look.
fn hinted(error: &impl std::fmt::Display) -> String {
    format!("{error} (the diff comes from the server, started with --action-arg)")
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
    /// In the pane's file order.
    folders: HashMap<String, Vec<PathBuf>>,
    /// The commit range a pane in that scope reads.
    ranges: HashMap<String, CommitRange>,
    recent: Recent,
    cap: usize,
    actions: Actions,
    /// The workspaces with a patch in flight.
    patching: HashSet<String>,
    /// The loop of each pane that follows. Dropping a task stops it.
    follows: HashMap<String, Task<()>>,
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
            ranges: HashMap::new(),
            recent: Recent::default(),
            cap: usize::from(GuiViewsSection::default().pane_cap),
            patching: HashSet::new(),
            follows: HashMap::new(),
        }
    }

    pub(crate) fn set_cap(&mut self, cap: u16) {
        self.cap = usize::from(cap);
    }

    pub(crate) fn has(&self, workspace: &str) -> bool {
        self.panes.contains_key(workspace)
    }

    /// Marks the pane as just used and drops those over the cap. A pane with an unsent comment stays.
    fn keep(&mut self, workspace: &str) {
        self.recent.touch(workspace);
        let panes = &self.panes;
        let drafting = |workspace: &str| panes.get(workspace).is_some_and(DiffPane::has_drafts);
        for gone in self.recent.evict(self.cap, drafting) {
            self.panes.remove(&gone);
            self.folders.remove(&gone);
            self.ranges.remove(&gone);
        }
    }

    /// Replaces the loop that follows the pane of `workspace`.
    pub(crate) fn follow(&mut self, workspace: &str, task: Task<()>) {
        self.follows.insert(workspace.to_owned(), task);
    }

    pub(crate) fn unfollow(&mut self, workspace: &str) {
        self.follows.remove(workspace);
    }

    #[cfg(test)]
    pub(crate) fn has_follow_loop(&self, workspace: &str) -> bool {
        self.follows.contains_key(workspace)
    }

    /// Drops the diffs of every workspace `listed` does not name.
    pub(crate) fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        self.follows.retain(|workspace, _| listed(workspace));
        let gone: Vec<String> = self
            .panes
            .keys()
            .filter(|workspace| !listed(workspace))
            .cloned()
            .collect();
        for workspace in gone {
            self.panes.remove(&workspace);
            self.folders.remove(&workspace);
            self.ranges.remove(&workspace);
            self.recent.forget(&workspace);
        }
    }

    /// Applies to open panes and those opened later.
    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.panes
            .values_mut()
            .for_each(|pane| pane.set_theme(theme.clone()));
        self.theme = theme;
    }

    /// The branch until the pane is first opened.
    pub(crate) fn scope(&self, workspace: &str) -> Scope {
        self.panes
            .get(workspace)
            .map_or(Scope::Branch, DiffPane::scope)
    }

    /// Can run off the UI thread.
    pub(crate) fn loader(&self, workspace: &str) -> Loader {
        let scope = self.scope(workspace);
        let commits = self
            .ranges
            .get(workspace)
            .filter(|_| scope == Scope::Commits);
        Loader {
            scope,
            commits: commits.cloned(),
            at: self.panes.get(workspace).and_then(DiffPane::pinned),
            daemon: self.daemon.clone(),
            root: self.root.clone(),
            ws: workspace.to_owned(),
        }
    }

    fn keep_folders(&mut self, workspace: &str, loaded: Loaded) -> Shown {
        let trail = trail_of(loaded.edits, &loaded.files);
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) = loaded.files.into_iter().unzip();
        let repos: Vec<String> = folders
            .iter()
            .filter_map(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        self.folders.insert(workspace.to_owned(), folders);
        Shown {
            findings: Findings::new(loaded.held).in_repos(repos.clone()),
            risks: Risks::new(loaded.risks).in_repos(repos),
            files,
            focus: loaded.focus,
            repos: loaded.repos,
            turn: loaded.turn,
            note: loaded.note,
            trail,
        }
    }

    pub(crate) fn ensure(&mut self, workspace: &str) {
        self.panes
            .entry(workspace.to_owned())
            .or_insert_with(|| DiffPane::new(Vec::new(), self.theme.clone(), pane_config()));
        self.keep(workspace);
    }

    #[cfg(test)]
    pub(crate) fn place(&mut self, workspace: &str, folders: Vec<PathBuf>) {
        self.folders.insert(workspace.to_owned(), folders);
    }

    /// Reads and shows on the calling thread.
    #[cfg(test)]
    fn open(&mut self, workspace: &str) -> Result<&mut DiffPane, String> {
        let loaded = self.loader(workspace).load()?;
        self.ensure(workspace);
        self.show_read(workspace, loaded, None, true)?;
        self.panes
            .get_mut(workspace)
            .ok_or_else(|| "no diff pane".to_owned())
    }

    /// Reads `scope` in place of the one shown.
    pub(crate) fn switch_loader(&self, workspace: &str, scope: Scope, at: Option<u64>) -> Loader {
        Loader {
            scope,
            at,
            commits: None,
            ..self.loader(workspace)
        }
    }

    /// Reads what a list row asked for: `commits`, else the diff shown, or the branch when that is a commit range.
    pub(crate) fn code_loader(&self, workspace: &str, commits: Option<CommitRange>) -> Loader {
        match (commits, self.scope(workspace)) {
            (Some(range), _) => Loader {
                commits: Some(range),
                ..self.switch_loader(workspace, Scope::Commits, None)
            },
            (None, Scope::Commits) => self.switch_loader(workspace, Scope::Branch, None),
            (None, _) => self.loader(workspace),
        }
    }

    /// The marks of the diff read for `workspace`.
    pub(crate) fn risks(&self, workspace: &str) -> &[Risk] {
        self.panes
            .get(workspace)
            .map_or(&[], |pane| pane.state().risks().items())
    }

    /// False when the pane does not hold that code, which it then says.
    pub(crate) fn show_code(&mut self, workspace: &str, code: &CodeRef) -> bool {
        self.panes
            .get_mut(workspace)
            .is_some_and(|pane| pane.show_code(code))
    }

    /// Whether a read is still for what the pane shows.
    fn current(&self, workspace: &str, loaded: &Loaded) -> bool {
        let pinned = self.panes.get(workspace).and_then(DiffPane::pinned);
        let scope = self.scope(workspace);
        let range = self
            .ranges
            .get(workspace)
            .filter(|_| scope == Scope::Commits);
        (loaded.scope, loaded.at, loaded.commits.as_ref()) == (scope, pinned, range)
    }

    /// `None` when the pane already shows that turn.
    pub(crate) fn turn_loader(&self, workspace: &str, at: u64) -> Option<Loader> {
        let shown = self.panes.get(workspace).is_some_and(|pane| {
            pane.scope() == Scope::Turn && pane.turn().is_some_and(|turn| turn.at == at)
        });
        (!shown).then(|| self.switch_loader(workspace, Scope::Turn, Some(at)))
    }

    /// Shows a read from [`switch_loader`](Self::switch_loader), at `file`. An `opening` read jumps to a new edit.
    pub(crate) fn show_read(
        &mut self,
        workspace: &str,
        loaded: Loaded,
        file: Option<(&str, &str)>,
        opening: bool,
    ) -> Result<(), String> {
        let scope = loaded.scope;
        if let Some(range) = &loaded.commits {
            self.ranges.insert(workspace.to_owned(), range.clone());
        }
        let shown = self.keep_folders(workspace, loaded);
        let pane = self.panes.get_mut(workspace).ok_or("no diff pane")?;
        pane.expect_repos(&shown.repos);
        pane.show(scope, shown.files, shown.focus);
        if opening {
            pane.set_trail(shown.trail);
        } else {
            pane.forget_edits();
            pane.keep_trail(shown.trail);
        }
        pane.set_repos(shown.repos);
        pane.set_findings(shown.findings);
        pane.set_risks(shown.risks);
        pane.describe(shown.turn, shown.note);
        file.map_or(Ok(()), |file| self.goto(workspace, file))
    }

    pub(crate) fn goto(
        &mut self,
        workspace: &str,
        (repo, path): (&str, &str),
    ) -> Result<(), String> {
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

    /// Returns whether what it shows changed. A read for a scope or turn
    /// the pane has left is dropped.
    pub(crate) fn install(&mut self, workspace: &str, loaded: Loaded) -> bool {
        if !self.has(workspace) {
            return false;
        }
        if !self.current(workspace, &loaded) {
            return false;
        }
        let shown = self.keep_folders(workspace, loaded);
        self.panes.get_mut(workspace).is_some_and(|pane| {
            let turned = pane.turn().map(|turn| turn.at) != shown.turn.as_ref().map(|turn| turn.at);
            let described = pane.describe(shown.turn, shown.note);
            pane.expect_repos(&shown.repos);
            let moved = pane.refresh(shown.files, shown.focus);
            let regrouped = pane.set_repos(shown.repos);
            if turned {
                pane.restart_edits();
            }
            let flagged = pane.set_risks(shown.risks);
            let followed = pane.set_trail(shown.trail);
            pane.set_findings(shown.findings)
                || followed
                || flagged
                || moved
                || regrouped
                || described
        })
    }

    pub(crate) fn file_path(&self, workspace: &str, file: usize) -> Option<PathBuf> {
        let folder = self.folders.get(workspace)?.get(file)?;
        let diff = self.panes.get(workspace)?.state().files().get(file)?;
        if diff.status == FileStatus::Deleted {
            return None;
        }
        Some(folder.join(&diff.path))
    }

    /// The one-hunk `patch` as `diff.patch`. One at a time for a workspace, until [`patched`](Self::patched).
    pub(crate) fn prepare_patch(
        &mut self,
        workspace: &str,
        action: PatchAction,
        patch: &str,
    ) -> Result<PatchJob, String> {
        if self.patching.contains(workspace) {
            return Err("A patch is still being applied".to_owned());
        }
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
        let post = self.actions.prepare(&ActionCall {
            action: Action::DiffPatch,
            args,
        })?;
        self.patching.insert(workspace.to_owned());
        Ok(PatchJob {
            post,
            loader: self.loader(workspace),
        })
    }

    /// Shows the read that followed a patch and keeps the cursor on that file. A refused post is the error.
    pub(crate) fn patched(&mut self, workspace: &str, patched: Patched) -> Result<(), String> {
        self.patching.remove(workspace);
        let reread = patched.read.map(|loaded| self.reread(workspace, loaded));
        patched.posted.and(reread)
    }

    /// Whether the pane left the scope that patch's read was for.
    pub(crate) fn left_scope(&self, workspace: &str, patched: &Patched) -> bool {
        patched
            .read
            .as_ref()
            .is_ok_and(|loaded| !self.current(workspace, loaded))
    }

    /// Dropped when the pane is gone or has left the scope the read was for.
    fn reread(&mut self, workspace: &str, loaded: Loaded) {
        if !self.has(workspace) || !self.current(workspace, &loaded) {
            return;
        }
        let shown = self.keep_folders(workspace, loaded);
        if let Some(pane) = self.panes.get_mut(workspace) {
            pane.describe(shown.turn, shown.note);
            pane.expect_repos(&shown.repos);
            pane.refresh_in_place(shown.files, shown.focus);
            pane.set_repos(shown.repos);
            pane.forget_edits();
            pane.set_findings(shown.findings);
            pane.set_risks(shown.risks);
            pane.keep_trail(shown.trail);
        }
    }

    pub(crate) fn writing(&self, workspace: &str) -> bool {
        self.panes.get(workspace).is_some_and(DiffPane::writing)
    }

    pub(crate) fn prepare_send(&mut self, workspace: &str, text: &str) -> Result<Pending, String> {
        self.actions.prepare(&send_call(workspace, text))
    }

    /// The diff's comments, sent with what stores them as findings.
    pub(crate) fn prepare_comments(
        &mut self,
        workspace: &str,
        text: &str,
        notes: &str,
    ) -> Result<Pending, String> {
        self.actions
            .prepare(&with_notes(send_call(workspace, text), Some(notes)))
    }

    pub(crate) fn prepare_panel(
        &mut self,
        action: Action,
        workspace: &str,
        seq: u64,
    ) -> Result<Pending, String> {
        let args = [
            ("workspace", workspace.to_owned()),
            ("seq", seq.to_string()),
        ]
        .map(|(name, value)| (name.to_owned(), serde_json::Value::String(value)))
        .into_iter()
        .collect();
        self.actions.prepare(&ActionCall { action, args })
    }

    pub(crate) fn sent(&mut self, workspace: &str, accepted: bool) {
        if let Some(pane) = self.panes.get_mut(workspace) {
            pane.sent(accepted);
        }
    }

    pub(crate) fn get(&mut self, workspace: &str) -> Option<&mut DiffPane> {
        self.panes.get_mut(workspace)
    }
}

pub(crate) fn pane_config() -> DiffConfig {
    DiffConfig {
        font_family: crate::fonts::MONO.into(),
        font_size: f32::from(text::CODE.size),
        row_height: text::CODE.line_height,
        number_width: 56.0,
        ligatures: true,
        record: crate::click_log::record,
        highlights: crate::providers::HIGHLIGHTS,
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

    #[test]
    fn only_the_most_recently_used_diffs_up_to_the_cap_are_kept() {
        let mut diffs = Diffs::new(PathBuf::from("/r"), Theme::darcula(), None);
        diffs.set_cap(2);
        for ws in ["a", "b", "c"] {
            diffs.ensure(ws);
        }
        diffs.ensure("b");
        diffs.ensure("d");

        assert_eq!(
            ["a", "b", "c", "d"].map(|ws| diffs.has(ws)),
            [false, true, false, true]
        );
    }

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

    /// Notes a read's request line and an action's body.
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
                "{{\"held\":[{{\"repo\":\"repo\",\"file\":\"a.txt\",\"line\":2,\"severity\":\"nit\",\"keep\":true,\"summary\":\"s\"}}],\"risks\":[{{\"repo\":\"repo\",\"file\":\"a.txt\",\"why\":\"r\"}}],\"repos\":[{{\"repo\":\"repo\",\"diff\":{diff}}}]}}"
            )
        } else {
            noted.lock().expect("lock").push(body);
            reply.to_owned()
        };
        stream
            .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{text}").as_bytes())
            .unwrap_or_default();
    }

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

    fn switch(diffs: &mut Diffs, scope: Scope, at: Option<u64>) -> Result<(), String> {
        let loaded = diffs.switch_loader("work", scope, at).load()?;
        diffs.show_read("work", loaded, None, false)
    }

    fn apply(diffs: &mut Diffs, action: PatchAction, patch: &str) -> Result<(), String> {
        let patched = diffs.prepare_patch("work", action, patch)?.run();
        diffs.patched("work", patched)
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
        switch(&mut diffs, Scope::Uncommitted, None).expect("switches");
        let installed = diffs.install("work", late);
        let asked = sent.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (installed, diffs.scope("work"), asked),
            (
                false,
                Scope::Uncommitted,
                [
                    "GET /view/diff/work?scope=branch HTTP/1.1",
                    "GET /view/diff/work?scope=branch HTTP/1.1",
                    "GET /view/diff/work?scope=uncommitted HTTP/1.1",
                ]
                .map(str::to_owned)
                .to_vec()
            )
        );
    }

    #[test]
    fn a_commit_range_is_asked_for_by_name_and_outlives_a_reload() {
        let dir = PathBuf::from("/tmp").join(format!("obg-range-{}", std::process::id()));
        let (mut diffs, sent) = diffs_on(&dir, "{}");
        diffs.open("work").expect("opens");
        let range = CommitRange {
            repo: "app".to_owned(),
            from: "ab12".to_owned(),
            to: "cd34".to_owned(),
        };
        let loaded = diffs
            .code_loader("work", Some(range))
            .load()
            .expect("reads");
        diffs.show_read("work", loaded, None, false).expect("shows");
        let reload = diffs.loader("work").load().expect("reads");
        diffs.install("work", reload);
        diffs.code_loader("work", None).load().expect("reads");
        let asked = sent.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        let between = "GET /view/diff/work?scope=commits&repo=app&from=ab12&to=cd34 HTTP/1.1";
        let branch = "GET /view/diff/work?scope=branch HTTP/1.1";
        assert_eq!(
            asked,
            [branch, between, between, branch]
                .map(str::to_owned)
                .to_vec()
        );
    }

    #[test]
    fn a_second_patch_waits_for_the_one_in_flight() {
        let dir = PathBuf::from("/tmp").join(format!("obg-twice-{}", std::process::id()));
        let (mut diffs, _sent) = diffs_on(&dir, "{\"id\":\"act-1\",\"status\":\"ok\"}");
        let patch = open_on_hunk(&mut diffs);
        let first = diffs.prepare_patch("work", PatchAction::Stage, &patch);
        let second = diffs.prepare_patch("work", PatchAction::Stage, &patch);
        let landed = first
            .map(PatchJob::run)
            .map(|read| diffs.patched("work", read));
        let third = diffs.prepare_patch("work", PatchAction::Stage, &patch);
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (second.err(), landed, third.is_ok()),
            (
                Some("A patch is still being applied".to_owned()),
                Ok(Ok(())),
                true
            )
        );
    }

    #[test]
    fn signalled_edits_become_places_in_the_diff_and_only_the_newest_is_latest() {
        let files = parse_diff(DIFF).expect("parses");
        let files: Vec<(PathBuf, FileDiff)> = files
            .into_iter()
            .map(|file| (PathBuf::from("/w/repo"), file))
            .collect();
        let edited = |repo: &str, path: &str| EditedFile {
            repo: repo.to_owned(),
            path: path.to_owned(),
        };
        let trail = trail_of(
            Some(Edits {
                seq: 4,
                latest: Some(edited("other", "a.txt")),
                recent: vec![edited("other", "a.txt"), edited("repo", "a.txt")],
            }),
            &files,
        );

        assert_eq!(
            trail,
            Trail {
                seq: Some(4),
                latest: None,
                recent: vec![0],
            }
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
                ListRow::Repo {
                    name, files, error, ..
                } => Some((name, files, error)),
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

    fn asked_on_a_turn_pick(name: &str, file: Option<(&str, &str)>) {
        let dir = PathBuf::from("/tmp").join(format!("obg-{name}-{}", std::process::id()));
        let (mut diffs, sent) = diffs_on(&dir, "{}");
        diffs.open("work").expect("opens");
        let shown = diffs
            .switch_loader("work", Scope::Turn, Some(1000))
            .load()
            .and_then(|loaded| diffs.show_read("work", loaded, file, false));
        let asked = sent.lock().expect("lock").last().cloned();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(
            (shown, asked.as_deref()),
            (
                Ok(()),
                Some("GET /view/diff/work?scope=turn&at=1000 HTTP/1.1")
            )
        );
    }

    #[test]
    fn a_pick_from_the_turns_panel_asks_for_that_turn() {
        asked_on_a_turn_pick("turn", Some(("repo", "a.txt")));
    }

    #[test]
    fn a_turn_with_no_recorded_files_still_asks_for_that_turn() {
        asked_on_a_turn_pick("bare-turn", None);
    }

    #[test]
    fn following_a_turn_already_shown_does_not_read_it_again() {
        let dir = PathBuf::from("/tmp").join(format!("obg-follow-{}", std::process::id()));
        let (mut diffs, _sent) = diffs_on(
            &dir,
            r#"{"repos":[],"turn":{"at":1000,"latest":false,"clock":"09:00"}}"#,
        );
        diffs.open("shown").expect("opens");
        let first = diffs.turn_loader("shown", 1000).map(|loader| {
            loader
                .load()
                .and_then(|loaded| diffs.show_read("shown", loaded, None, false))
        });
        let again = diffs.turn_loader("shown", 1000).is_some();
        let other = diffs.turn_loader("shown", 2000).is_some();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!((first, again, other), (Some(Ok(())), false, true));
    }

    #[test]
    fn the_findings_of_a_read_mark_the_file_of_their_repo() {
        let dir = PathBuf::from("/tmp").join(format!("obg-held-{}", std::process::id()));
        let (mut diffs, _posted) = diffs_on(&dir, "{}");
        let marks = diffs.open("held").map(|pane| {
            let why = pane.state().risks().get(0).map(|risk| risk.why.clone());
            (pane.state().findings().counts(0, "a.txt"), why)
        });
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!(marks, Ok(((1, 0), Some("r".to_owned()))));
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
                config.number_width,
                config.ligatures
            ),
            ("Fira Code", 16.0, 24, 56.0, true)
        );
    }

    #[test]
    fn a_hunk_action_is_posted_to_obd_with_the_repo_of_the_file_and_the_diff_is_read_again() {
        let dir = PathBuf::from("/tmp").join(format!("obg-diffs-{}", std::process::id()));
        let (mut diffs, posted) = diffs_on(&dir, "{\"id\":\"act-1\",\"status\":\"ok\"}");
        let patch = open_on_hunk(&mut diffs);
        let applied = apply(&mut diffs, PatchAction::Stage, &patch);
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

    fn press_send(diffs: &mut Diffs) -> String {
        let pane = diffs.get("work").expect("a pane");
        pane.key(&ob_gui_api::Key {
            name: "enter".to_owned(),
            modifiers: ob_gui_api::Modifiers::CTRL,
        });
        match pane.take_effects().pop() {
            Some(ob_gui_diff_gpui::Effect::Send { text, .. }) => text,
            _ => String::new(),
        }
    }

    fn comment_on_first_line(diffs: &mut Diffs) {
        open_on_hunk(diffs);
        let pane = diffs.get("work").expect("a pane");
        for (name, text) in [
            ("j", None),
            ("i", None),
            ("w", Some("why")),
            ("enter", None),
        ] {
            if pane.writing() {
                pane.write(name, text);
            } else {
                pane.key(&ob_gui_api::Key {
                    name: name.to_owned(),
                    modifiers: ob_gui_api::Modifiers::NONE,
                });
            }
        }
    }

    #[test]
    fn sent_comments_are_cleared_and_refused_ones_kept() {
        let cases = [
            ("ok", "{\"id\":\"act-1\",\"status\":\"ok\"}", Ok(()), 0),
            (
                "no",
                "{\"id\":\"act-1\",\"status\":\"failed\",\"error\":\"no agent\"}",
                Err("no agent".to_owned()),
                1,
            ),
        ];
        for (name, reply, result, left) in cases {
            let dir = PathBuf::from("/tmp").join(format!("obg-send-{name}-{}", std::process::id()));
            let (mut diffs, posted) = diffs_on(&dir, reply);
            comment_on_first_line(&mut diffs);
            let text = press_send(&mut diffs);
            let sent = diffs.prepare_send("work", &text).and_then(Pending::send);
            diffs.sent("work", sent.is_ok());
            let asked = posted.lock().expect("lock").join(" ");
            let kept = diffs
                .get("work")
                .map(|pane| pane.state().comments().items().len());
            std::fs::remove_dir_all(&dir).unwrap_or_default();

            assert!(asked.contains("why"), "{asked}");
            assert_eq!((sent, kept), (result, Some(left)));
        }
    }

    #[test]
    fn a_refusal_from_obd_is_the_error_and_no_socket_says_obd_serves_the_diff() {
        let dir = PathBuf::from("/tmp").join(format!("obg-refused-{}", std::process::id()));
        let (mut diffs, sent) = diffs_on(
            &dir,
            "{\"id\":\"act-1\",\"status\":\"failed\",\"error\":\"git apply failed\\n\"}",
        );
        let patch = open_on_hunk(&mut diffs);
        let refused = apply(&mut diffs, PatchAction::Revert, &patch);
        let asked = sent.lock().expect("lock").clone();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        let mut alone = Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
        assert!(
            asked
                .last()
                .is_some_and(|line| line.starts_with("GET /view/diff/work")),
            "a refused patch reads the diff again: {asked:?}"
        );
        assert_eq!(
            (refused, alone.open("w").err()),
            (Err("git apply failed".to_owned()), Some(no_daemon()))
        );
    }
}
