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
    /// An empty root is the
    /// working folder and an empty name is no name, as `path.resolve` and `||` read them. None only when there is no
    /// `HOME` to default the root from, or when the root holds a pre-rename `.ws` folder and no `.overbridge`
    /// (TypeScript migrates it).
    pub fn from_vars(get: impl Fn(&str) -> Option<String>, cwd: PathBuf) -> Option<Self> {
        let root = match get("OVERBRIDGE_ROOT") {
            Some(row) => absolute(&cwd, Path::new(&row)),
            None => Path::new(&get("HOME")?).join("workspaces"),
        };
        let root = std::fs::canonicalize(&root).unwrap_or(root);

        // TypeScript renames a pre-rename `.ws` meta folder on first use; a native write must not create `.overbridge` first
        if root.join(".ws").is_dir() && !root.join(".overbridge").exists() {
            return None;
        }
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

/// Variables 2.0 stopped reading, as the suffix of the removed `WS_*` name and of its `OVERBRIDGE_*` replacement.
const REMOVED: [&str; 4] = ["ROOT", "NAME", "SELF", "SESSION"];

/// The startup error for a removed `WS_*` variable that is set while its `OVERBRIDGE_*` replacement is not: left alone it would be ignored silently.
#[must_use]
pub fn removed_var_error(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    REMOVED.into_iter().find_map(|key| {
        (get(&format!("WS_{key}")).is_some() && get(&format!("OVERBRIDGE_{key}")).is_none())
            .then(|| format!("overbridge: WS_{key} was removed in 2.0, use OVERBRIDGE_{key}"))
    })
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
    fn an_empty_root_is_the_working_folder_and_an_empty_name_is_none() {
        let env = env_of(
            &[("OVERBRIDGE_ROOT", ""), ("OVERBRIDGE_NAME", "")],
            "/nonexistent/ws/ENG-2",
        );

        assert_eq!(
            env.map(|env| (env.root, env.name)),
            Some((PathBuf::from("/nonexistent/ws/ENG-2"), None))
        );
    }

    #[test]
    fn a_root_with_only_the_pre_rename_meta_folder_is_left_to_typescript() {
        let root = std::env::temp_dir().join(format!("ob-env-ws-{}", std::process::id()));
        std::fs::create_dir_all(root.join(".ws")).unwrap();
        let root_text = root.to_str().unwrap().to_owned();
        let before = env_of(&[("OVERBRIDGE_ROOT", &root_text)], &root_text);
        std::fs::create_dir_all(root.join(".overbridge")).unwrap();
        let after = env_of(&[("OVERBRIDGE_ROOT", &root_text)], &root_text).map(|env| env.name);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!((before, after), (None, Some(None)));
    }

    #[rstest::rstest]
    #[case::nothing(&[], None)]
    #[case::new_only(&[("OVERBRIDGE_ROOT", "/x"), ("OVERBRIDGE_NAME", "b")], None)]
    #[case::name(&[("WS_NAME", "a")], Some("overbridge: WS_NAME was removed in 2.0, use OVERBRIDGE_NAME"))]
    #[case::root(&[("WS_ROOT", "/x")], Some("overbridge: WS_ROOT was removed in 2.0, use OVERBRIDGE_ROOT"))]
    #[case::session(&[("WS_SESSION", "s")], Some("overbridge: WS_SESSION was removed in 2.0, use OVERBRIDGE_SESSION"))]
    #[case::new_wins(&[("WS_NAME", "a"), ("OVERBRIDGE_NAME", "b")], None)]
    fn a_removed_variable_with_no_replacement_is_an_error(
        #[case] vars: &[(&str, &str)],
        #[case] want: Option<&str>,
    ) {
        let got = removed_var_error(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        });

        assert_eq!(got.as_deref(), want);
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
