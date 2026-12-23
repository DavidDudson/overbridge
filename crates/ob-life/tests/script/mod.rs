//! Executable fixture scripts for the tests that run one.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::common::Res;

/// Write an executable script from a child process. Written from here, another test's fork can still hold the
/// write handle when the script runs, which fails with "Text file busy".
pub(crate) fn write_script(path: &Path, body: impl AsRef<[u8]>) -> Res<()> {
    let mut child = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(&mut child.stdin.take().ok_or("no stdin")?, body.as_ref())?;
    if !child.wait()?.success() {
        return Err(format!("could not write {}", path.display()).into());
    }

    Ok(())
}
