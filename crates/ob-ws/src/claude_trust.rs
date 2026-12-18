//! Claude's record of the folders it trusts (`src/claude-trust.ts`): `projects.<folder>.hasTrustDialogAccepted` in Claude's global config.
//!
//! The config file is Claude's own and holds much more than trust, so an edit keeps every key where it was and writes through
//! a sibling and a rename, since Claude rewrites the file while it runs.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use ob_fs::{FsError, write_atomic_mode};
use serde_json::{Map, Value};

const TRUST_KEY: &str = "hasTrustDialogAccepted";
const PROJECTS_KEY: &str = "projects";

/// The mode of a config this module creates: it holds Claude's sign-in, so only the user reads it.
const PRIVATE_MODE: u32 = 0o600;

/// A change to Claude's folder trust that could not be made.
#[derive(Debug, thiserror::Error)]
pub enum ClaudeTrustError {
    /// The folder is not strictly below the root, and overbridge only trusts folders it creates.
    #[error(
        "refusing to change Claude trust for {path}: it is not a workspace folder under {root}"
    )]
    NotOwned { path: String, root: String },
    /// The config file could not be written.
    #[error(transparent)]
    Write(#[from] FsError),
}

/// Claude's global config, where it records which folders the user has trusted: `.claude.json` in `config_dir`
/// (`$CLAUDE_CONFIG_DIR`; an empty value counts as unset), else in `home`.
#[must_use]
pub fn claude_config_path(config_dir: Option<&Path>, home: &Path) -> PathBuf {
    config_dir
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(home)
        .join(".claude.json")
}

fn real_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `dir` with symlinks resolved when it exists, when it is strictly below `root`.
fn owned_folder(root: &Path, dir: &Path) -> Result<PathBuf, ClaudeTrustError> {
    let top = real_path(root);
    let path = real_path(dir);

    if path == top || !path.starts_with(&top) {
        return Err(ClaudeTrustError::NotOwned {
            path: path.display().to_string(),
            root: top.display().to_string(),
        });
    }

    Ok(path)
}

/// The config as an object: empty when the file is absent, none (after a warning) when it is not a JSON object.
fn read_config(file: &Path, warn: &dyn Fn(&str)) -> Option<Map<String, Value>> {
    match fs::read_to_string(file) {
        Err(fault) if fault.kind() == io::ErrorKind::NotFound => return Some(Map::new()),
        Err(_) => {}
        Ok(text) => {
            if let Ok(Value::Object(config)) = serde_json::from_str::<Value>(&text) {
                return Some(config);
            }
        }
    }
    warn(&format!(
        "warning: {} is not a JSON object; left it alone, so Claude may ask to trust this workspace",
        file.display()
    ));

    None
}

/// Apply `change` to the `projects` object; it returns the new object, or none when nothing changes.
fn update_projects(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
    change: impl FnOnce(&Map<String, Value>, &str) -> Option<Map<String, Value>>,
) -> Result<(), ClaudeTrustError> {
    let path = owned_folder(root, dir)?;
    let Some(mut config) = read_config(config_file, warn) else {
        return Ok(());
    };
    let projects = config
        .get(PROJECTS_KEY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(next) = change(&projects, &path.display().to_string()) else {
        return Ok(());
    };
    config.insert(PROJECTS_KEY.to_owned(), Value::Object(next));
    let mut text =
        serde_json::to_string_pretty(&Value::Object(config)).map_err(|source| FsError::Json {
            path: config_file.to_path_buf(),
            source,
        })?;
    text.push('\n');
    let mode =
        fs::metadata(config_file).map_or(PRIVATE_MODE, |meta| meta.permissions().mode() & 0o777);

    Ok(write_atomic_mode(config_file, text.as_bytes(), mode)?)
}

fn without_key(map: &Map<String, Value>, key: &str) -> Map<String, Value> {
    map.iter()
        .filter(|(name, _)| name.as_str() != key)
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// Mark workspace folder `dir` as trusted in Claude, so a session started there skips the trust prompt.
///
/// A config that is not a JSON object is left alone with a warning.
///
/// # Errors
/// [`ClaudeTrustError`] when `dir` is not strictly below `root` or the config cannot be written.
pub fn trust_folder(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), ClaudeTrustError> {
    update_projects(config_file, root, dir, warn, |projects, path| {
        let entry = projects.get(path).and_then(Value::as_object);

        if entry.and_then(|fields| fields.get(TRUST_KEY)) == Some(&Value::Bool(true)) {
            return None;
        }
        let mut trusted = entry.cloned().unwrap_or_default();
        trusted.insert(TRUST_KEY.to_owned(), Value::Bool(true));
        let mut next = projects.clone();
        next.insert(path.to_owned(), Value::Object(trusted));

        Some(next)
    })
}

/// Drop the trust overbridge recorded for workspace folder `dir`, and the folder's entry once nothing else is in it.
///
/// A folder that keeps other settings moves to the end of `projects`, as the TypeScript rewrite does.
///
/// # Errors
/// [`ClaudeTrustError`] when `dir` is not strictly below `root` or the config cannot be written.
pub fn untrust_folder(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), ClaudeTrustError> {
    update_projects(config_file, root, dir, warn, |projects, path| {
        let entry = projects
            .get(path)
            .and_then(Value::as_object)
            .filter(|fields| fields.contains_key(TRUST_KEY))?;
        let rest = without_key(entry, TRUST_KEY);
        let mut next = without_key(projects, path);

        if !rest.is_empty() {
            next.insert(path.to_owned(), Value::Object(rest));
        }

        Some(next)
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use std::os::unix::fs::PermissionsExt as _;

    use super::{ClaudeTrustError, claude_config_path, trust_folder};

    #[rstest]
    #[case(Some("/cfg"), "/home/u", "/cfg/.claude.json")]
    #[case(Some(""), "/home/u", "/home/u/.claude.json")]
    #[case(None, "/home/u", "/home/u/.claude.json")]
    fn the_config_is_in_the_config_dir_or_else_home(
        #[case] config_dir: Option<&str>,
        #[case] home: &str,
        #[case] want: &str,
    ) {
        assert_eq!(
            claude_config_path(config_dir.map(Path::new), Path::new(home)),
            Path::new(want)
        );
    }

    #[rstest]
    #[case(None, 0o600)]
    #[case(Some(0o640), 0o640)]
    fn the_config_keeps_its_mode_and_a_new_one_is_private(
        #[case] existing: Option<u32>,
        #[case] want: u32,
    ) {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("w1");
        fs::create_dir_all(&workspace).unwrap();
        let config = root.path().join(".claude.json");

        if let Some(mode) = existing {
            fs::write(&config, "{}").unwrap();
            fs::set_permissions(&config, fs::Permissions::from_mode(mode)).unwrap();
        }
        trust_folder(&config, root.path(), &workspace, &|_| {}).unwrap();

        assert_eq!(
            fs::metadata(&config).unwrap().permissions().mode() & 0o777,
            want
        );
    }

    #[test]
    fn an_unwritable_config_is_an_error_not_a_panic() {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("w1");
        fs::create_dir_all(&workspace).unwrap();
        let warned = RefCell::new(Vec::<String>::new());
        let missing_parent = root.path().join("no/such/dir/.claude.json");

        let got = trust_folder(&missing_parent, root.path(), &workspace, &|text| {
            warned.borrow_mut().push(text.to_owned());
        });

        assert!(matches!(got, Err(ClaudeTrustError::Write(_))));
        assert_eq!(*warned.borrow(), Vec::<String>::new());
    }
}
