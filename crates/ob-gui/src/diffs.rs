//! The diff panes of the window: one per workspace, loaded from the `git diff` of its repo folders on first use.

use std::collections::HashMap;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ob_diff::{FileDiff, FileStatus, parse_diff};
use ob_gui_api::Theme;
use ob_gui_diff::PatchAction;
use ob_gui_diff_gpui::{DiffConfig, DiffPane};

/// How long one `git diff` may run before it is killed.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The folders of `workspace` that are git worktrees: each has a `.git` entry.
pub(crate) fn repo_dirs(workspace: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(workspace) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(".git").exists())
        .collect();
    dirs.sort();
    dirs
}

/// Reads `source` to its end on its own thread, so no pipe of the child fills while another is waited on.
fn drain<R: Read + Send + 'static>(mut source: R) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        source.read_to_string(&mut text).unwrap_or_default();
        sender.send(text).unwrap_or_default();
    });
    receiver
}

/// Runs `git args` in `dir` with `input` on its stdin and returns its stdout; an error carries git's stderr when
/// git fails, and is also what a run past [`GIT_TIMEOUT`] gives.
fn git(dir: &Path, args: &[&str], input: &str) -> Result<String, String> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = drain(child.stdout.take().ok_or("no stdout")?);
    let stderr = drain(child.stderr.take().ok_or("no stderr")?);
    let input = input.to_owned();
    // A git that exits before it reads its input closes the pipe: its status and stderr say why.
    thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap_or_default());
    let timeout = || format!("git {} in {} timed out", args.join(" "), dir.display());
    let Ok(text) = stdout.recv_timeout(GIT_TIMEOUT) else {
        child.kill().unwrap_or_default();
        child.wait().unwrap_or_default();
        return Err(timeout());
    };
    let errors = stderr.recv_timeout(GIT_TIMEOUT).unwrap_or_default();
    let status = child.wait().map_err(|error| error.to_string())?;
    if status.success() {
        Ok(text)
    } else {
        Err(format!("git {} failed: {}", args.join(" "), errors.trim()))
    }
}

/// The files of a diff, each with the repo folder it came from.
pub(crate) type Loaded = Vec<(PathBuf, FileDiff)>;

/// The files changed in every repo folder of `workspace`, each with the folder its path is relative to.
pub(crate) fn load(workspace: &Path) -> Result<Loaded, String> {
    let mut files = Vec::new();
    for dir in repo_dirs(workspace) {
        let text = git(&dir, &["diff", "--no-color", "--no-ext-diff", "HEAD"], "")?;
        let parsed = parse_diff(&text).map_err(|error| error.to_string())?;
        files.extend(parsed.into_iter().map(|file| (dir.clone(), file)));
    }
    Ok(files)
}

pub(crate) struct Diffs {
    root: PathBuf,
    theme: Theme,
    panes: HashMap<String, DiffPane>,
    /// The repo folder of each file of a workspace's diff, in the pane's file order.
    folders: HashMap<String, Vec<PathBuf>>,
}

impl Diffs {
    pub(crate) fn new(root: PathBuf, theme: Theme) -> Self {
        Self {
            root,
            theme,
            panes: HashMap::new(),
            folders: HashMap::new(),
        }
    }

    /// The pane of `workspace`, reloading its files each time it is asked to open.
    pub(crate) fn open(&mut self, workspace: &str) -> Result<&mut DiffPane, String> {
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) =
            load(&self.root.join(workspace))?.into_iter().unzip();
        self.folders.insert(workspace.to_owned(), folders);
        let pane = self.panes.entry(workspace.to_owned()).or_insert_with(|| {
            DiffPane::new(Vec::new(), self.theme.clone(), DiffConfig::default())
        });
        pane.set_files(files);
        Ok(pane)
    }

    /// The folder that holds the repo folders of `workspace`.
    pub(crate) fn folder(&self, workspace: &str) -> PathBuf {
        self.root.join(workspace)
    }

    /// Shows a diff loaded by [`load`] off the UI thread; a pane that follows moves to the first file that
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

    /// Applies the one-hunk `patch` to the repo of the file under the pane's cursor, then reloads the diff and
    /// keeps the cursor on that file.
    pub(crate) fn apply(
        &mut self,
        workspace: &str,
        action: PatchAction,
        patch: &str,
    ) -> Result<(), String> {
        let dir = self
            .panes
            .get(workspace)
            .and_then(|pane| pane.state().current_file())
            .zip(self.folders.get(workspace))
            .and_then(|(file, folders)| folders.get(file).cloned())
            .ok_or("no file under the cursor")?;
        git(&dir, action.git_args(), patch)?;
        let (folders, files): (Vec<PathBuf>, Vec<FileDiff>) =
            load(&self.root.join(workspace))?.into_iter().unzip();
        self.folders.insert(workspace.to_owned(), folders);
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
    use ob_gui_api::Pane as _;
    use pretty_assertions::assert_eq;

    use super::*;

    fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args, "").unwrap_or_default()
    }

    #[test]
    fn staging_a_hunk_reaches_the_index_of_the_repo_the_file_came_from() {
        let root = std::env::temp_dir().join(format!("ob-gui-apply-{}", std::process::id()));
        let repo = root.join("work").join("repo");
        std::fs::create_dir_all(&repo).unwrap_or_default();
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "t"],
        ] {
            run(&repo, args);
        }
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap_or_default();
        run(&repo, &["add", "a.txt"]);
        run(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "first"],
        );
        std::fs::write(repo.join("a.txt"), "one\nthree\n").unwrap_or_default();

        let mut diffs = Diffs::new(root.clone(), Theme::darcula());
        let files = diffs.open("work").map(|pane| pane.state().files().len());
        let patch = diffs
            .get("work")
            .and_then(|pane| pane.state().cursor_hunk_patch());
        let before = run(&repo, &["diff", "--cached", "--name-only"]);
        // The cursor starts on the file header, which has no hunk: nothing to apply yet.
        let on_header = patch.is_none();
        let hunk = diffs.get("work").map(|pane| {
            pane.key(&ob_gui_api::Key {
                name: "n".to_owned(),
                modifiers: ob_gui_api::Modifiers::NONE,
            });
            pane.state().cursor_hunk_patch()
        });
        let applied = hunk
            .flatten()
            .map(|text| diffs.apply("work", PatchAction::Stage, &text));
        let after = run(&repo, &["diff", "--cached", "--name-only"]);
        std::fs::remove_dir_all(&root).unwrap_or_default();
        assert_eq!(
            (files, on_header, before.as_str(), applied, after.as_str()),
            (Ok(1), true, "", Some(Ok(())), "a.txt\n")
        );
    }

    #[test]
    fn only_folders_with_a_git_entry_are_repos_and_they_come_sorted() {
        let root = std::env::temp_dir().join(format!("ob-gui-diffs-{}", std::process::id()));
        for (folder, git) in [("zeta", true), ("alpha", true), ("notes", false)] {
            std::fs::create_dir_all(root.join(folder)).unwrap_or_default();
            if git {
                std::fs::write(root.join(folder).join(".git"), "gitdir: x").unwrap_or_default();
            }
        }
        let names: Vec<String> = repo_dirs(&root)
            .iter()
            .filter_map(|dir| dir.file_name()?.to_str().map(str::to_owned))
            .collect();
        std::fs::remove_dir_all(&root).unwrap_or_default();
        assert_eq!(names, ["alpha", "zeta"]);
    }
}
