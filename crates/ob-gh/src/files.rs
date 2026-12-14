//! Files shared with the TypeScript server: written whole by rename, so a reader never sees half a file.

use std::fs;
use std::io::Write as _;
use std::path::Path;

/// Write `text` to `file` (parent folders made) through a `<name>.<pid>.tmp` beside it, with `mode`.
///
/// # Errors
/// The text of the I/O failure.
pub(crate) fn write_atomic(file: &Path, text: &str, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let dir = file.parent().ok_or_else(|| "no parent folder".to_owned())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "no file name".to_owned())?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    fs::rename(&tmp, file).map_err(|e| e.to_string())
}
