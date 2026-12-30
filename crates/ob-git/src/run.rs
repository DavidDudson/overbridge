//! The one time-limited, metered `git` spawn.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

/// The least time output gets to be read once `git` has exited.
const READ_GRACE: Duration = Duration::from_secs(1);

/// How long a `git` asked to stop may spend removing its partial work.
const STOP_GRACE: Duration = Duration::from_secs(2);

/// What a `git` that ran to its end said, untrimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub enum GitRunError {
    #[error(transparent)]
    Start(#[from] io::Error),
    #[error("timed out")]
    TimedOut,
}

/// `git -C <dir> <args>`, or `git <args>` with no `dir`; stopped past `limit`.
///
/// # Errors
/// It could not start, or ran past `limit`.
pub fn run_git(
    dir: Option<&Path>,
    args: &[&str],
    limit: Duration,
) -> Result<GitOutput, GitRunError> {
    let mut command = Command::new("git");

    if let Some(dir) = dir {
        command.arg("-C").arg(dir);
    }
    command.args(args);

    capture(command, limit)
}

/// Trimmed stdout of [`run_git`] in `dir` when it exits 0, else none.
#[must_use]
pub fn git_text(dir: &Path, args: &[&str], limit: Duration) -> Option<String> {
    run_git(Some(dir), args, limit)
        .ok()
        .filter(|output| output.ok)
        .map(|output| output.stdout.trim().to_owned())
}

pub(crate) fn capture(mut command: Command, limit: Duration) -> Result<GitOutput, GitRunError> {
    ob_meter::count_spawn(command.get_program(), command.get_args());
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let began = Instant::now();
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = ob_spawn::wait_or_terminate(&mut child, limit, STOP_GRACE, terminate);
    let Some(status) = status else {
        return Err(GitRunError::TimedOut);
    };
    // a descendant that inherited a pipe can hold it open after git is gone
    let left = limit.saturating_sub(began.elapsed()).max(READ_GRACE);
    let Ok(stdout) = stdout.recv_timeout(left) else {
        return Err(GitRunError::TimedOut);
    };

    Ok(GitOutput {
        ok: status.success(),
        stdout: stdout?,
        stderr: stderr
            .recv_timeout(READ_GRACE)
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default(),
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<io::Result<String>> {
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let mut buf = Vec::new();
        let read = pipe.map_or(Ok(0), |mut pipe| pipe.read_to_end(&mut buf));

        tx.send(read.map(|_| String::from_utf8_lossy(&buf).into_owned()))
            .unwrap_or_default();
    });

    rx
}

fn terminate(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        kill_process(pid, Signal::TERM).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_call_past_its_limit_is_stopped() {
        let mut command = Command::new("sleep");
        command.arg("60");

        assert!(matches!(
            capture(command, Duration::ZERO),
            Err(GitRunError::TimedOut)
        ));
    }

    #[test]
    fn both_streams_and_the_exit_are_kept() -> Result<(), GitRunError> {
        let mut command = Command::new("sh");
        command.args(["-c", "echo out; echo err >&2; exit 3"]);

        assert_eq!(
            capture(command, Duration::from_secs(30))?,
            GitOutput {
                ok: false,
                stdout: "out\n".to_owned(),
                stderr: "err\n".to_owned(),
            }
        );

        Ok(())
    }

    #[test]
    fn a_descendant_holding_stdout_does_not_fail_an_exited_call() -> Result<(), GitRunError> {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 1.2 & echo out"]);

        assert_eq!(capture(command, Duration::from_secs(30))?.stdout, "out\n");

        Ok(())
    }

    #[test]
    fn a_git_call_is_metered() {
        let before = ob_meter::JobUse::now().children;
        let text = git_text(Path::new("."), &["--version"], Duration::from_secs(30));

        assert!(text.is_some_and(|text| text.starts_with("git version")));
        assert!(ob_meter::JobUse::now().children > before);
    }
}
