//! The diff panes of the window: one per workspace, loaded from the `git diff` of its repo folders on first use.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ob_diff::{FileDiff, parse_diff};
use ob_gui_api::Theme;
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

/// The text of `git diff HEAD` in `dir`; an error when git fails or runs past [`GIT_TIMEOUT`].
fn git_diff(dir: &Path) -> Result<String, String> {
    let mut child = Command::new("git")
        .args(["diff", "--no-color", "--no-ext-diff", "HEAD"])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let read = stdout.read_to_string(&mut text).map(|_| text);
        sender.send(read).unwrap_or_default();
    });
    match receiver.recv_timeout(GIT_TIMEOUT) {
        Ok(Ok(text)) => {
            child.wait().map_err(|error| error.to_string())?;
            Ok(text)
        }
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => {
            child.kill().unwrap_or_default();
            child.wait().unwrap_or_default();
            Err(format!("git diff in {} timed out", dir.display()))
        }
    }
}

/// The files changed in every repo folder of `workspace`.
fn load(workspace: &Path) -> Result<Vec<FileDiff>, String> {
    let mut files = Vec::new();
    for dir in repo_dirs(workspace) {
        let text = git_diff(&dir)?;
        files.extend(parse_diff(&text).map_err(|error| error.to_string())?);
    }
    Ok(files)
}

pub(crate) struct Diffs {
    root: PathBuf,
    theme: Theme,
    panes: HashMap<String, DiffPane>,
}

impl Diffs {
    pub(crate) fn new(root: PathBuf, theme: Theme) -> Self {
        Self {
            root,
            theme,
            panes: HashMap::new(),
        }
    }

    /// The pane of `workspace`, reloading its files each time it is asked to open.
    pub(crate) fn open(&mut self, workspace: &str) -> Result<&mut DiffPane, String> {
        let files = load(&self.root.join(workspace))?;
        let pane = self.panes.entry(workspace.to_owned()).or_insert_with(|| {
            DiffPane::new(Vec::new(), self.theme.clone(), DiffConfig::default())
        });
        pane.set_files(files);
        Ok(pane)
    }

    /// The pane of `workspace` once opened.
    pub(crate) fn get(&mut self, workspace: &str) -> Option<&mut DiffPane> {
        self.panes.get_mut(workspace)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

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
