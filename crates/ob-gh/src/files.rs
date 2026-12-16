//! Files shared with the TypeScript server: written whole by rename, so a reader never sees half a file.

use std::fs;
use std::io;
use std::path::Path;

/// Write `text` to `file` (parent folders made) through a temp file beside it, with `mode`.
///
/// # Errors
/// The text of the I/O failure.
pub(crate) fn write_atomic(file: &Path, text: &str, mode: u32) -> io::Result<()> {
    let dir = file
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent folder"))?;
    fs::create_dir_all(dir)?;
    ob_fs::write_atomic_mode(file, text.as_bytes(), mode).map_err(io::Error::other)
}
