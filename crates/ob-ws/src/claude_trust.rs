//! Sets `hasTrustDialogAccepted` in the folder's entry of `projects` in `.claude.json`, so a session started there
//! skips the trust prompt.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, StateLock, SystemPace, link_target, write_shared};
use serde_json::{Map, Value as Json};

use crate::agent_settings::pretty;

const TRUST_KEY: &str = "hasTrustDialogAccepted";

#[derive(Debug, thiserror::Error)]
pub enum ClaudeTrustError {
    #[error(
        "refusing to change Claude trust for {path}. It is not a workspace folder under {root}"
    )]
    /// Not strictly below the root: overbridge only trusts folders it creates.
    NotOwned { path: String, root: String },
    #[error("{file}: {source}")]
    Io {
        file: String,
        #[source]
        source: io::Error,
    },
}

/// The lock of the real config file. Claude Code's own lock is `.claude.json.lock`, so this is not that name.
fn lock_config(config_file: &Path) -> io::Result<StateLock> {
    let mut lock = link_target(config_file)?.into_os_string();
    lock.push(".overbridge.lock");

    StateLock::acquire(Path::new(&lock), LockPolicy::default(), &SystemPace)
        .map_err(io::Error::other)
}

/// `path` with symlinks resolved, though it may not exist yet: the deepest existing ancestor is resolved and the
/// missing tail re-appended. None for a dangling symlink, where a write would land unknown.
fn real_path(path: &Path) -> Option<PathBuf> {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = path.to_path_buf();

    loop {
        if let Ok(resolved) = fs::canonicalize(&cur) {
            return Some(tail.iter().rev().fold(resolved, |acc, part| acc.join(part)));
        }

        if fs::symlink_metadata(&cur).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return None;
        }
        tail.push(cur.file_name()?.to_owned());
        cur = cur.parent()?.to_path_buf();
    }
}

fn update_projects(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
    change: impl FnOnce(&Map<String, Json>, &str) -> Option<Map<String, Json>>,
) -> Result<(), ClaudeTrustError> {
    let path = real_path(dir).unwrap_or_else(|| dir.to_path_buf());
    let top = real_path(root).unwrap_or_else(|| root.to_path_buf());
    let own = path != top && path.starts_with(&top);

    if !own {
        return Err(ClaudeTrustError::NotOwned {
            path: path.display().to_string(),
            root: root.display().to_string(),
        });
    }
    let io_fault = |source| ClaudeTrustError::Io {
        file: config_file.display().to_string(),
        source,
    };
    // held over the read and the write, so two launches never drop each other's entry
    let _lock = lock_config(config_file).map_err(io_fault)?;
    let config: Map<String, Json> = match fs::read_to_string(config_file) {
        Err(fault) if fault.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(fault) => return Err(io_fault(fault)),
        Ok(text) => {
            let Ok(Json::Object(map)) = serde_json::from_str::<Json>(&text) else {
                warn(&format!(
                    "warning: {} is not a JSON object. overbridge left it alone, so Claude may ask to trust this workspace",
                    config_file.display()
                ));

                return Ok(());
            };

            map
        }
    };
    let projects = match config.get("projects") {
        Some(Json::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    let Some(next) = change(&projects, &path.display().to_string()) else {
        return Ok(());
    };
    let mut out = config;
    out.insert("projects".to_owned(), Json::Object(next));

    write_shared(config_file, pretty(&Json::Object(out)).as_bytes())
        .map_err(|fault| io_fault(fault.into()))
}

/// Marks workspace folder `dir` trusted.
///
/// # Errors
/// `dir` is not below `root` or the config cannot be written.
pub fn claude_trust(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), ClaudeTrustError> {
    update_projects(config_file, root, dir, warn, |projects, path| {
        let entry = projects.get(path).and_then(Json::as_object);

        if entry.and_then(|found| found.get(TRUST_KEY)) == Some(&Json::Bool(true)) {
            return None;
        }
        let mut trusted = entry.cloned().unwrap_or_default();
        trusted.insert(TRUST_KEY.to_owned(), Json::Bool(true));
        let mut next = projects.clone();
        next.insert(path.to_owned(), Json::Object(trusted));

        Some(next)
    })
}

/// Drops the trust overbridge recorded for `dir`, and the folder's entry once empty.
///
/// # Errors
/// `dir` is not below `root` or the config cannot be written.
pub fn claude_untrust(
    config_file: &Path,
    root: &Path,
    dir: &Path,
    warn: &dyn Fn(&str),
) -> Result<(), ClaudeTrustError> {
    update_projects(config_file, root, dir, warn, |projects, path| {
        let entry = projects.get(path).and_then(Json::as_object)?;

        if !entry.contains_key(TRUST_KEY) {
            return None;
        }
        let rest: Map<String, Json> = entry
            .iter()
            .filter(|(key, _)| key.as_str() != TRUST_KEY)
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut next: Map<String, Json> = projects
            .iter()
            .filter(|(key, _)| key.as_str() != path)
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();

        if !rest.is_empty() {
            next.insert(path.to_owned(), Json::Object(rest));
        }

        Some(next)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use pretty_assertions::assert_eq;
    use serde_json::{Value as Json, json};

    use super::{ClaudeTrustError, claude_trust, claude_untrust};

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        config: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let top = fs::canonicalize(dir.path()).unwrap();
        let root = top.join("workspaces");
        fs::create_dir_all(root.join("a")).unwrap();
        let config = top.join("claude.json");

        Fixture {
            _dir: dir,
            root,
            config,
        }
    }

    fn read(config: &Path) -> Json {
        serde_json::from_str(&fs::read_to_string(config).unwrap()).unwrap()
    }

    #[test]
    fn trust_creates_the_config_and_keeps_every_other_key() {
        let fixture = fixture();
        let folder = fixture.root.join("a");
        let key = folder.display().to_string();

        claude_trust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();
        assert_eq!(
            read(&fixture.config),
            json!({"projects": {key.clone(): {"hasTrustDialogAccepted": true}}})
        );

        fs::write(
            &fixture.config,
            json!({"numStartups": 3, "projects": {"/x": {"allowedTools": ["x"]}, key.clone(): {"lastCost": 1}}}).to_string(),
        )
        .unwrap();
        claude_trust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();
        assert_eq!(
            fs::read_to_string(&fixture.config).unwrap(),
            format!(
                "{{\n  \"numStartups\": 3,\n  \"projects\": {{\n    \"/x\": {{\n      \"allowedTools\": [\n        \"x\"\n      ]\n    }},\n    \"{key}\": {{\n      \"lastCost\": 1,\n      \"hasTrustDialogAccepted\": true\n    }}\n  }}\n}}\n"
            )
        );
    }

    #[test]
    fn an_already_trusted_folder_does_not_rewrite_the_file() {
        let fixture = fixture();
        let folder = fixture.root.join("a");
        let body = format!(
            "{{\"projects\":{{\"{}\":{{\"hasTrustDialogAccepted\":true}}}}}}",
            folder.display()
        );
        fs::write(&fixture.config, &body).unwrap();

        claude_trust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();

        assert_eq!(fs::read_to_string(&fixture.config).unwrap(), body);
    }

    #[test]
    fn folders_outside_the_root_and_the_root_itself_are_refused() {
        let fixture = fixture();
        fs::write(&fixture.config, "{\"projects\":{}}").unwrap();

        for dir in [fixture.root.clone(), PathBuf::from("/elsewhere")] {
            assert!(matches!(
                claude_trust(&fixture.config, &fixture.root, &dir, &|_| {}),
                Err(ClaudeTrustError::NotOwned { .. })
            ));
        }
        assert_eq!(read(&fixture.config), json!({"projects": {}}));
    }

    #[test]
    fn a_workspace_root_behind_a_symlink_still_owns_its_folders() {
        let fixture = fixture();
        let link = fixture.root.with_file_name("linked");
        std::os::unix::fs::symlink(&fixture.root, &link).unwrap();
        let key = fixture.root.join("a").display().to_string();

        claude_trust(&fixture.config, &link, &link.join("a"), &|_| {}).unwrap();

        assert_eq!(
            read(&fixture.config),
            json!({"projects": {key: {"hasTrustDialogAccepted": true}}})
        );
    }

    #[test]
    fn rewriting_the_config_keeps_its_mode_and_symlink() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let fixture = fixture();
        let real = fixture.config.with_file_name("real.json");
        fs::write(&real, "{}").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &fixture.config).unwrap();

        claude_trust(
            &fixture.config,
            &fixture.root,
            &fixture.root.join("a"),
            &|_| {},
        )
        .unwrap();

        assert!(fs::symlink_metadata(&fixture.config).unwrap().is_symlink());
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            read(&real),
            json!({"projects": {fixture.root.join("a").display().to_string(): {"hasTrustDialogAccepted": true}}})
        );
    }

    fn trust(fixture: &Fixture, folder: &Path) {
        claude_trust(&fixture.config, &fixture.root, folder, &|_| {}).unwrap();
    }

    #[test]
    fn concurrent_trust_writes_keep_every_entry() {
        let fixture = fixture();
        let folders: Vec<PathBuf> = (0..16)
            .map(|at| fixture.root.join(format!("w{at}")))
            .collect();

        std::thread::scope(|scope| {
            for folder in &folders {
                scope.spawn(|| trust(&fixture, folder));
            }
        });

        assert_eq!(
            read(&fixture.config)["projects"].as_object().unwrap().len(),
            16
        );
    }

    #[test]
    fn a_config_that_is_not_an_object_is_left_alone_with_a_warning() {
        let fixture = fixture();
        let warned = std::cell::RefCell::new(Vec::new());
        fs::write(&fixture.config, "{ not json").unwrap();

        claude_trust(
            &fixture.config,
            &fixture.root,
            &fixture.root.join("a"),
            &|text| {
                warned.borrow_mut().push(text.to_owned());
            },
        )
        .unwrap();

        assert_eq!(fs::read_to_string(&fixture.config).unwrap(), "{ not json");
        assert_eq!(
            *warned.borrow(),
            [format!(
                "warning: {} is not a JSON object. overbridge left it alone, so Claude may ask to trust this workspace",
                fixture.config.display()
            )]
        );
    }

    #[test]
    fn untrust_drops_the_key_and_the_entry_once_nothing_else_is_in_it() {
        let fixture = fixture();
        let folder = fixture.root.join("a");
        let key = folder.display().to_string();

        claude_untrust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();
        assert!(!fixture.config.exists());

        fs::write(
            &fixture.config,
            json!({"projects": {key.clone(): {"hasTrustDialogAccepted": true}, "/b": {"hasTrustDialogAccepted": true}}}).to_string(),
        )
        .unwrap();
        claude_untrust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();
        assert_eq!(
            read(&fixture.config),
            json!({"projects": {"/b": {"hasTrustDialogAccepted": true}}})
        );

        fs::write(
            &fixture.config,
            json!({"projects": {key.clone(): {"hasTrustDialogAccepted": true, "lastCost": 1}}})
                .to_string(),
        )
        .unwrap();
        claude_untrust(&fixture.config, &fixture.root, &folder, &|_| {}).unwrap();
        assert_eq!(
            read(&fixture.config),
            json!({"projects": {key: {"lastCost": 1}}})
        );
    }
}
