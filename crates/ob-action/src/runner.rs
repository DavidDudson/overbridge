//! Running `git`: one bounded call, with its stdin and the stderr of a failure.

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::error::Failure;

/// Runs `git` in a folder. The seam of the diff host: a test can put a fake behind it.
pub trait Git: Send + Sync {
    /// Runs `git args` in `dir` with `input` on its stdin and returns its stdout.
    ///
    /// # Errors
    /// Git failed (the error carries its stderr), could not start, or ran past the time limit.
    fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure>;
}

/// The `git` on `PATH`, killed after `timeout`.
#[derive(Debug, Clone, Copy)]
pub struct SystemGit {
    timeout: Duration,
}

impl SystemGit {
    /// A runner that gives each call `timeout`.
    #[must_use]
    pub const fn new(timeout: Duration) -> Self {
        Self { timeout }
    }
}

/// Reads `source` to its end on its own thread, so no pipe of the child fills while another is waited on.
fn drain<R: Read + Send + 'static>(mut source: R) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        source.read_to_end(&mut bytes).unwrap_or_default();
        sender
            .send(String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
    });
    receiver
}

impl Git for SystemGit {
    fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure> {
        let mut child = Command::new("git")
            .args(args)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(Failure::from)?;
        let mut stdin = child.stdin.take().ok_or_else(|| Failure::new("no stdin"))?;
        let stdout = drain(
            child
                .stdout
                .take()
                .ok_or_else(|| Failure::new("no stdout"))?,
        );
        let stderr = drain(
            child
                .stderr
                .take()
                .ok_or_else(|| Failure::new("no stderr"))?,
        );
        let input = input.to_owned();
        // A git that exits before it reads its input closes the pipe: its status and stderr say why.
        thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap_or_default());
        let Ok(text) = stdout.recv_timeout(self.timeout) else {
            child.kill().unwrap_or_default();
            child.wait().unwrap_or_default();
            return Err(Failure::new(format!(
                "git {} in {} timed out",
                args.join(" "),
                dir.display()
            )));
        };
        let errors = stderr.recv_timeout(self.timeout).unwrap_or_default();
        let status = child.wait().map_err(Failure::from)?;
        if status.success() {
            Ok(text)
        } else {
            Err(Failure::new(format!(
                "git {} failed: {}",
                args.join(" "),
                errors.trim()
            )))
        }
    }
}
