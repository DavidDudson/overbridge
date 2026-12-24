//! Fake programs the tests run.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Put the executable `body` at `path` by rename: writing over a script something is still starting fails with "Text file busy".
pub(crate) fn write(path: &Path, body: impl AsRef<[u8]>) -> std::io::Result<()> {
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    // tests write one path from several threads at once, so each write renames its own file
    let fresh = path.with_extension(format!("new{}", WRITES.fetch_add(1, Ordering::Relaxed)));

    std::fs::write(&fresh, body)?;
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&fresh, path)
}
