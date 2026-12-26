use std::fs;
use std::fs::Permissions;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use crate::{Change, MigrateError};

/// A path as it was.
struct Before {
    path: PathBuf,
    was: Was,
}

enum Was {
    Absent,
    File { bytes: Vec<u8>, mode: u32 },
    Link(PathBuf),
}

fn before(path: &Path) -> Result<Before, MigrateError> {
    let fail = |err| MigrateError::io(path)(err);
    let was = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Was::Link(fs::read_link(path).map_err(fail)?),
        Ok(meta) => Was::File {
            bytes: fs::read(path).map_err(fail)?,
            mode: meta.permissions().mode() & 0o7777,
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Was::Absent,
        Err(err) => return Err(fail(err)),
    };

    Ok(Before {
        path: path.to_path_buf(),
        was,
    })
}

/// A symlinked file is written through, so the link stays.
fn target(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn write(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<(), MigrateError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(MigrateError::io(dir))?;
    }
    let Some(mode) = mode else {
        return Ok(ob_fs::write_atomic(path, bytes)?);
    };

    ob_fs::write_atomic_mode(path, bytes, mode)?;
    // the umask narrows the mode a file is created with
    fs::set_permissions(path, Permissions::from_mode(mode)).map_err(MigrateError::io(path))
}

fn remove(path: &Path) -> Result<(), MigrateError> {
    match fs::remove_file(path) {
        Err(err) if !matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Err(MigrateError::io(path)(err))
        }
        _ => Ok(()),
    }
}

fn restore(saved: &Before) -> Result<(), MigrateError> {
    match &saved.was {
        Was::File { bytes, mode } => write(&saved.path, bytes, Some(*mode)),
        Was::Absent => remove(&saved.path),
        Was::Link(to) => remove(&saved.path)
            .and_then(|()| symlink(to, &saved.path).map_err(MigrateError::io(&saved.path))),
    }
}

/// Makes every change, then runs `commit`. When either fails, every file is put back.
pub(crate) fn apply(
    changes: &[Change],
    commit: impl FnOnce() -> Result<(), MigrateError>,
) -> Result<(), MigrateError> {
    let saved = changes
        .iter()
        .filter_map(|change| match change {
            Change::Write { path, .. } => Some(before(&target(path))),
            // Removing a link removes the link, not what it names.
            Change::Remove { path } => Some(before(path)),
            Change::Manual { .. } => None,
        })
        .collect::<Result<Vec<_>, _>>()?;
    let done = changes
        .iter()
        .try_for_each(|change| match change {
            Change::Write { path, contents } => {
                let path = target(path);
                let mode =
                    saved
                        .iter()
                        .find(|one| one.path == path)
                        .and_then(|one| match one.was {
                            Was::File { mode, .. } => Some(mode),
                            Was::Absent | Was::Link(_) => None,
                        });

                write(&path, contents.as_bytes(), mode)
            }
            Change::Remove { path } => remove(path),
            Change::Manual { .. } => Ok(()),
        })
        .and_then(|()| commit());

    done.map_err(|why| {
        let stuck: Vec<String> = saved
            .iter()
            .rev()
            .filter_map(|one| restore(one).err().map(|err| err.to_string()))
            .collect();

        if stuck.is_empty() {
            why
        } else {
            MigrateError::Stuck {
                cause: Box::new(why),
                stuck,
            }
        }
    })
}
