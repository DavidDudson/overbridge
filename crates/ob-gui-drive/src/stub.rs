//! The stub daemon of the window under capture, reached on its socket in the compositor's runtime directory.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The stub answers at once; a longer silence means it is gone.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The window's stub socket: `ob-gui-stub-<pid>.sock` in `dir`.
fn socket(dir: &Path) -> Result<PathBuf, String> {
    std::fs::read_dir(dir)
        .map_err(|why| format!("{}: {why}", dir.display()))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("ob-gui-stub-")
                        && Path::new(name).extension().is_some_and(|ext| ext == "sock")
                })
        })
        .ok_or_else(|| format!("no stub socket in {}", dir.display()))
}

/// Fails when the scenario has no step `name` to run.
pub(crate) fn advance(name: &str) -> Result<(), String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let sock = socket(Path::new(&dir))?;
    let failed = |why: std::io::Error| format!("{}: {why}", sock.display());
    let mut stream = UnixStream::connect(&sock).map_err(failed)?;
    stream.set_read_timeout(Some(TIMEOUT)).map_err(failed)?;
    write!(
        stream,
        "POST /fixture/advance/{name} HTTP/1.0\r\ncontent-length: 0\r\n\r\n"
    )
    .map_err(failed)?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).map_err(failed)?;
    let status = answer.lines().next().unwrap_or_default();

    (status.split_whitespace().nth(1) == Some("200"))
        .then_some(())
        .ok_or_else(|| format!("the stub refused advance {name}: {status}"))
}
