//! One bounded `git` call: the CLI under a time limit, killed past it.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Stdout of `git -C dir args` when it exits 0 within `timeout`; `None` when it cannot run, fails or runs out of time.
/// `index` becomes `GIT_INDEX_FILE`.
pub(crate) fn run(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }

    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let mut buf = Vec::new();
        let read = stdout.read_to_end(&mut buf).is_ok();
        tx.send((read, buf)).unwrap_or_default();
    });

    if let Ok((true, buf)) = rx.recv_timeout(timeout) {
        let status = child.wait().ok()?;

        status
            .success()
            .then(|| String::from_utf8_lossy(&buf).into_owned())
    } else {
        child.kill().unwrap_or_default();
        child.wait().unwrap_or_default();

        None
    }
}

/// `run` with the output trimmed, as `git()` in `src/turn-snapshot.ts`.
pub(crate) fn run_trim(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    run(dir, args, index, timeout).map(|text| crate::js::js_trim(&text).to_owned())
}
