//! Where the root, the current workspace and the working folder come from, as `src/paths.ts` reads them.

use std::path::{Component, Path, PathBuf};

/// The process context a command runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    /// The workspaces root (`OVERBRIDGE_ROOT`, else `~/workspaces`), symlinks resolved when it exists.
    pub root: PathBuf,
    /// The working folder.
    pub cwd: PathBuf,
    /// The workspace this process is bound to: `OVERBRIDGE_NAME`, else the folder under the root.
    pub name: Option<String>,
}

impl Env {
    /// The context from variable lookups `get` and the working folder `cwd`.
    ///
    /// None when TypeScript must judge: a pre-rename `WS_*` variable is in use (it prints a deprecation line),
    /// or a value is empty.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>, cwd: PathBuf) -> Option<Self> {
        let legacy_only = |new: &str, old: &str| get(new).is_none() && get(old).is_some();

        if legacy_only("OVERBRIDGE_ROOT", "WS_ROOT") || legacy_only("OVERBRIDGE_NAME", "WS_NAME") {
            return None;
        }
        let root = match get("OVERBRIDGE_ROOT") {
            Some(row) if row.is_empty() => return None,
            Some(row) => absolute(&cwd, Path::new(&row)),
            None => Path::new(&get("HOME")?).join("workspaces"),
        };
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let name = match get("OVERBRIDGE_NAME") {
            Some(count) if !count.is_empty() => Some(count),
            _ => workspace_of(&root, &cwd),
        };

        Some(Self { root, cwd, name })
    }

    /// The context of this process.
    #[must_use]
    pub fn from_process() -> Option<Self> {
        Self::from_vars(|key| std::env::var(key).ok(), std::env::current_dir().ok()?)
    }

    /// `<root>/.overbridge`.
    #[must_use]
    pub fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }
}

/// `p` made absolute against `cwd` and normalised without touching the disk, as `path.resolve` does.
pub(crate) fn absolute(cwd: &Path, part: &Path) -> PathBuf {
    let mut out = PathBuf::new();

    for ch in cwd.join(part).components() {
        match ch {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                out.push(other);
            }
        }
    }

    out
}

/// The first folder of `dir` under `root`, unless it is hidden.
fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = absolute(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let first = rel.components().next()?.as_os_str().to_str()?.to_owned();

    (!first.starts_with('.')).then_some(first)
}

/// The repo of the worktree containing `dir` (`<root>/<ws>/<repo>/…`).
#[must_use]
pub fn repo_of(root: &Path, dir: &Path) -> Option<String> {
    let rel = absolute(Path::new("/"), dir)
        .strip_prefix(root)
        .ok()?
        .to_path_buf();
    let mut parts = rel
        .components()
        .map(|ch| ch.as_os_str().to_str().map(str::to_owned));
    let ws = parts.next()??;
    let repo = parts.next()??;

    (!ws.starts_with('.') && !repo.starts_with('.')).then_some(repo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn env_of(vars: &[(&str, &str)], cwd: &str) -> Option<Env> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        Env::from_vars(
            |key| {
                vars.iter()
                    .find(|(count, _)| count == key)
                    .map(|(_, value)| value.clone())
            },
            PathBuf::from(cwd),
        )
    }

    #[test]
    fn name_comes_from_the_variable_before_the_folder() {
        let env = env_of(
            &[
                ("OVERBRIDGE_ROOT", "/nonexistent/ws"),
                ("OVERBRIDGE_NAME", "bound"),
            ],
            "/nonexistent/ws/other/repo",
        );

        assert_eq!(env.and_then(|err| err.name), Some("bound".to_owned()));
    }

    #[test]
    fn name_comes_from_the_folder_under_the_root() {
        let env = env_of(
            &[("OVERBRIDGE_ROOT", "/nonexistent/ws")],
            "/nonexistent/ws/ENG-1/app/src",
        );

        assert_eq!(env.and_then(|err| err.name), Some("ENG-1".to_owned()));
    }

    #[test]
    fn a_hidden_folder_or_one_outside_the_root_binds_no_workspace() {
        let hidden = env_of(
            &[("OVERBRIDGE_ROOT", "/nonexistent/ws")],
            "/nonexistent/ws/.overbridge/tmp",
        );
        let outside = env_of(&[("OVERBRIDGE_ROOT", "/nonexistent/ws")], "/elsewhere");

        assert_eq!(
            (
                hidden.and_then(|err| err.name),
                outside.and_then(|err| err.name)
            ),
            (None, None)
        );
    }

    #[test]
    fn a_legacy_variable_alone_leaves_the_command_to_typescript() {
        assert_eq!(env_of(&[("WS_ROOT", "/x")], "/x"), None);
        assert_eq!(
            env_of(&[("OVERBRIDGE_ROOT", "/x"), ("WS_NAME", "a")], "/x"),
            None
        );
    }

    #[test]
    fn repo_is_the_second_folder() {
        let root = Path::new("/r");

        assert_eq!(
            repo_of(root, Path::new("/r/ws/app/src")),
            Some("app".to_owned())
        );
        assert_eq!(repo_of(root, Path::new("/r/ws")), None);
        assert_eq!(repo_of(root, Path::new("/r/.bare/app.git")), None);
    }
}
