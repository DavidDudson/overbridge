//! Where the root, the current workspace and the working folder come from.

use ob_shellview::Vocabulary;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use ob_proto::state_view::{self, StateError, Workspaces};

/// The process context a command runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    /// The workspaces root (`OVERBRIDGE_ROOT`, else `~/workspaces`), symlinks resolved when it exists.
    pub root: PathBuf,
    /// The working folder.
    pub cwd: PathBuf,
    /// The workspace this process is bound to: `OVERBRIDGE_NAME`, else the folder under the root.
    pub name: Option<String>,
    /// The tool names of the providers this binary links: a root config load judges `request.allow` by them.
    pub vocabulary: Vocabulary,
}

impl Env {
    /// The context from variable lookups `get` and the working folder `cwd`.
    ///
    /// A relative root is under `cwd`, an empty root or name is unset. None only when there is no root and no `HOME`.
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
        cwd: PathBuf,
        vocabulary: Vocabulary,
    ) -> Option<Self> {
        let env_root = get("OVERBRIDGE_ROOT")
            .filter(|root| !root.is_empty())
            .map(|root| cwd.join(root));
        let root = ob_fs::find_root(
            env_root.as_deref().map(Path::as_os_str),
            get("HOME").as_deref().map(OsStr::new),
        )?;

        let name = match get("OVERBRIDGE_NAME") {
            Some(count) if !count.is_empty() => Some(count),
            _ => workspace_of(&root, &cwd),
        };

        Some(Self {
            root,
            cwd,
            name,
            vocabulary,
        })
    }

    /// The context of this process.
    #[must_use]
    pub fn from_process(vocabulary: Vocabulary) -> Option<Self> {
        Self::from_vars(
            |key| std::env::var(key).ok(),
            std::env::current_dir().ok()?,
            vocabulary,
        )
    }

    /// `<root>/.overbridge`.
    #[must_use]
    pub fn meta(&self) -> PathBuf {
        self.root.join(".overbridge")
    }
}

/// The branch workspace `ws`'s claim of `repo` was cut from; none when that is the default or there is no
/// such claim or no `state.json`.
///
/// # Errors
/// `state.json` cannot be read or is malformed on the way to the claim.
pub fn claim_base(root: &Path, ws: &str, repo: &str) -> Result<Option<String>, StateError> {
    let text = match std::fs::read_to_string(root.join(".overbridge").join("state.json")) {
        Ok(text) => text,
        Err(fault) if fault.kind() == ErrorKind::NotFound => return Ok(None),
        Err(fault) => return Err(StateError::Unreadable(fault)),
    };
    let state = state_view::parse(&text)?;
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(None);
    };
    let Some(claim) = record.claim(repo)? else {
        return Ok(None);
    };

    Ok(claim.base()?.map(str::to_owned))
}

/// `part` made absolute against `cwd` and normalised without touching the disk.
#[must_use]
pub fn absolute(cwd: &Path, part: &Path) -> PathBuf {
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
#[must_use]
pub fn workspace_of(root: &Path, dir: &Path) -> Option<String> {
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
            ob_provider_all::PROVIDERS.vocabulary(),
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
    fn an_empty_root_is_workspaces_under_home_and_an_empty_name_is_none() {
        let env = env_of(
            &[
                ("OVERBRIDGE_ROOT", ""),
                ("OVERBRIDGE_NAME", ""),
                ("HOME", "/nonexistent/home"),
            ],
            "/nonexistent/elsewhere",
        );

        assert_eq!(
            env.map(|env| (env.root, env.name)),
            Some((PathBuf::from("/nonexistent/home/workspaces"), None))
        );
    }

    #[test]
    fn dot_dot_after_a_symlink_in_a_relative_root_follows_the_link() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let top = tmp.path().canonicalize()?;
        std::fs::create_dir_all(top.join("b/c"))?;
        std::fs::create_dir_all(top.join("b/ws"))?;
        std::os::unix::fs::symlink(top.join("b/c"), top.join("link"))?;

        let env = env_of(&[("OVERBRIDGE_ROOT", "link/../ws")], &top.to_string_lossy());

        assert_eq!(env.map(|env| env.root), Some(top.join("b/ws")));
        Ok(())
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

    #[test]
    fn a_claim_base_is_read_and_a_damaged_state_file_is_not_the_default()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let meta = tmp.path().join(".overbridge");
        std::fs::create_dir_all(&meta)?;
        let read = || claim_base(tmp.path(), "w1", "app");

        assert_eq!(read()?, None);
        std::fs::write(
            meta.join("state.json"),
            r#"{"workspaces":{"w1":{"repos":{"app":{"base":"4-api"}}}}}"#,
        )?;
        assert_eq!(read()?, Some("4-api".to_owned()));
        std::fs::write(meta.join("state.json"), r#"{"workspaces":"#)?;
        assert!(matches!(read(), Err(StateError::Syntax(_))));

        Ok(())
    }
}
