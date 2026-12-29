//! Rewrites of files that people and other programs own too, such as `.claude.json`.

use std::fs;
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use crate::atomic::temp_path;
use crate::error::FsError;

/// As many links as Linux follows before it calls them a loop.
const LINK_HOPS: usize = 40;

/// Owner-only, for a file that does not exist yet.
const NEW_MODE: u32 = 0o600;

/// The file `path` names once its symlinks are followed; it need not exist.
///
/// # Errors
///
/// [`FsError::Io`] when a link cannot be read or the links loop.
pub fn link_target(path: &Path) -> Result<PathBuf, FsError> {
    let mut at = path.to_path_buf();

    for _ in 0..LINK_HOPS {
        match fs::read_link(&at) {
            Ok(to) => at = at.parent().map_or_else(|| to.clone(), |dir| dir.join(&to)),
            // not a link, or not there
            Err(err) if matches!(err.kind(), ErrorKind::InvalidInput | ErrorKind::NotFound) => {
                return Ok(at);
            }
            Err(err) => return Err(FsError::io(path)(err)),
        }
    }

    Err(FsError::io(path)(io::Error::other("too many symlinks")))
}

/// Atomically rewrites the file behind `path`, keeping its mode (0600 when new) and any symlink to it.
///
/// # Errors
///
/// [`FsError::Io`] when the file cannot be read, written or renamed; the temp file is then removed.
pub fn write_shared(path: &Path, bytes: &[u8]) -> Result<(), FsError> {
    let target = link_target(path)?;
    let mode = match fs::metadata(&target) {
        Ok(meta) => meta.permissions().mode() & 0o7777,
        Err(err) if err.kind() == ErrorKind::NotFound => NEW_MODE,
        Err(err) => return Err(FsError::io(&target)(err)),
    };
    let tmp = temp_path(&target);

    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(NEW_MODE)
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            // after the write, and exact: the umask narrows a mode given at creation
            file.set_permissions(fs::Permissions::from_mode(mode))
        })
        .and_then(|()| fs::rename(&tmp, &target))
        .map_err(|source| {
            drop(fs::remove_file(&tmp));
            FsError::io(&target)(source)
        })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[rstest]
    #[case::narrow(0o600)]
    #[case::wider_than_the_umask(0o666)]
    fn a_rewrite_keeps_the_mode(#[case] want: u32) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(want)).unwrap();

        write_shared(&file, b"new").unwrap();

        assert_eq!(
            (fs::read_to_string(&file).unwrap(), mode(&file)),
            ("new".to_owned(), want)
        );
    }

    #[test]
    fn a_write_through_a_dangling_link_creates_its_target_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        symlink("real", &link).unwrap();

        write_shared(&link, b"new").unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(mode(&dir.path().join("real")), 0o600);
    }

    #[test]
    fn a_link_loop_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("loop");
        symlink("loop", &link).unwrap();

        assert!(write_shared(&link, b"new").is_err());
    }
}
