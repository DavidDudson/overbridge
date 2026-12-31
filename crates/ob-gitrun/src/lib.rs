//! The one time-limited, metered `git` spawn. `ob-git` re-exports it; a crate below `ob-git` uses it directly.

use std::ffi::OsStr;
use std::io::{self, Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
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

impl GitOutput {
    /// Both streams without surrounding whitespace.
    #[must_use]
    pub fn trimmed(self) -> Self {
        Self {
            ok: self.ok,
            stdout: self.stdout.trim().to_owned(),
            stderr: self.stderr.trim().to_owned(),
        }
    }
}

/// [`GitOutput`] with the bytes and the exit code untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBytes {
    pub ok: bool,
    /// None when a signal ended it.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum GitRunError {
    #[error(transparent)]
    Start(#[from] io::Error),
    #[error("git timed out")]
    TimedOut,
    #[error("stdout passed {0} bytes")]
    TooLarge(usize),
}

/// One `git` call being built. [`Git::output`] and [`Git::run`] are the only ways to start it.
#[derive(Debug)]
#[must_use]
pub struct Git {
    command: Command,
    input: Vec<u8>,
    cap: Option<usize>,
}

impl Default for Git {
    fn default() -> Self {
        Self::new()
    }
}

impl Git {
    pub fn new() -> Self {
        Self::of(Command::new("git"))
    }

    /// `git -C <dir>`.
    pub fn at(dir: &Path) -> Self {
        Self::new().arg("-C").arg(dir)
    }

    const fn of(command: Command) -> Self {
        Self {
            command,
            input: Vec::new(),
            cap: None,
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.command.arg(arg);

        self
    }

    pub fn args(mut self, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Self {
        self.command.args(args);

        self
    }

    pub fn current_dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.command.current_dir(dir);

        self
    }

    pub fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.command.env(name, value);

        self
    }

    pub fn envs(
        mut self,
        vars: impl IntoIterator<Item = (impl AsRef<OsStr>, impl AsRef<OsStr>)>,
    ) -> Self {
        self.command.envs(vars);

        self
    }

    pub fn env_clear(mut self) -> Self {
        self.command.env_clear();

        self
    }

    /// What `git` reads on stdin; none when empty.
    pub fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.input = input.into();

        self
    }

    /// The call fails with [`GitRunError::TooLarge`] when stdout passes `bytes`.
    pub const fn cap(mut self, bytes: usize) -> Self {
        self.cap = Some(bytes);

        self
    }

    /// Stopped past `limit`.
    ///
    /// # Errors
    /// It could not start, ran past `limit` or printed past its cap.
    pub fn output(self, limit: Duration) -> Result<GitBytes, GitRunError> {
        let Self {
            mut command,
            input,
            cap,
        } = self;
        ob_meter::count_spawn(command.get_program(), command.get_args());
        let stdin = if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        };
        let mut child = command
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let began = Instant::now();
        // one byte past the cap tells a full output from a cut one
        let most = cap.map_or(u64::MAX, |bytes| {
            u64::try_from(bytes).map_or(u64::MAX, |bytes| bytes.saturating_add(1))
        });
        let stdout = drain(child.stdout.take().map(|pipe| pipe.take(most)));
        let (stderr, stderr_read) = drain_kept(child.stderr.take());

        if let Some(mut pipe) = child.stdin.take() {
            // a git that exits before it reads closes the pipe: its status says why
            thread::spawn(move || drop(pipe.write_all(&input)));
        }
        let status = ob_spawn::wait_or_terminate(&mut child, limit, STOP_GRACE, terminate)
            .ok_or(GitRunError::TimedOut)?;
        // a descendant that inherited a pipe can hold it open after git is gone
        let left = limit.saturating_sub(began.elapsed()).max(READ_GRACE);
        let stdout = stdout
            .recv_timeout(left)
            .map_err(|_unread| GitRunError::TimedOut)??;

        if let Some(bytes) = cap.filter(|bytes| stdout.len() > *bytes) {
            return Err(GitRunError::TooLarge(bytes));
        }

        // a failure's reason is kept even when a descendant never closes stderr
        stderr_read.recv_timeout(READ_GRACE).unwrap_or_default();
        let stderr = std::mem::take(&mut *stderr.lock().unwrap_or_else(PoisonError::into_inner));

        Ok(GitBytes {
            ok: status.success(),
            code: status.code(),
            stdout,
            stderr,
        })
    }

    /// [`Git::output`] as text.
    ///
    /// # Errors
    /// As [`Git::output`].
    pub fn run(self, limit: Duration) -> Result<GitOutput, GitRunError> {
        self.output(limit).map(|done| GitOutput {
            ok: done.ok,
            stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
        })
    }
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
    dir.map_or_else(Git::new, Git::at).args(args).run(limit)
}

/// Trimmed stdout of [`run_git`] in `dir` when it exits 0, else none.
#[must_use]
pub fn git_text(dir: &Path, args: &[&str], limit: Duration) -> Option<String> {
    run_git(Some(dir), args, limit)
        .ok()
        .filter(|output| output.ok)
        .map(|output| output.stdout.trim().to_owned())
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<io::Result<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let mut buf = Vec::new();
        let read = pipe.map_or(Ok(0), |mut pipe| pipe.read_to_end(&mut buf));

        tx.send(read.map(|_| buf)).unwrap_or_default();
    });

    rx
}

#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl io::Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);

        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// [`drain`] whose bytes can be read before the pipe closes.
fn drain_kept(
    pipe: Option<impl Read + Send + 'static>,
) -> (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let mut sink = Kept::default();
    let bytes = Arc::clone(&sink.0);

    thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            // an unreadable stderr leaves what was read, and the status still stands
            io::copy(&mut pipe, &mut sink).unwrap_or_default();
        }
        tx.send(()).unwrap_or_default();
    });

    (bytes, rx)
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

    const LIMIT: Duration = Duration::from_secs(30);

    fn sh(script: &str) -> Git {
        let mut command = Command::new("sh");
        command.args(["-c", script]);

        Git::of(command)
    }

    #[test]
    fn a_call_past_its_limit_is_stopped() {
        assert!(matches!(
            sh("sleep 60").output(Duration::ZERO),
            Err(GitRunError::TimedOut)
        ));
    }

    #[test]
    fn both_streams_and_the_exit_are_kept() -> Result<(), GitRunError> {
        assert_eq!(
            sh("echo out; echo err >&2; exit 3").run(LIMIT)?,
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
        assert_eq!(sh("sleep 1.2 & echo out").run(LIMIT)?.stdout, "out\n");

        Ok(())
    }

    #[test]
    fn a_descendant_holding_stderr_keeps_what_was_said() -> Result<(), GitRunError> {
        assert_eq!(
            sh("sleep 3 >/dev/null & echo fatal >&2").run(LIMIT)?.stderr,
            "fatal\n"
        );

        Ok(())
    }

    #[test]
    fn a_descendant_holding_stdout_past_the_limit_fails_the_call() {
        assert!(matches!(
            sh("sleep 5 & echo out").run(Duration::from_secs(1)),
            Err(GitRunError::TimedOut)
        ));
    }

    #[test]
    fn input_reaches_stdin() -> Result<(), GitRunError> {
        assert_eq!(sh("cat").input("patch").run(LIMIT)?.stdout, "patch");

        Ok(())
    }

    #[test]
    fn stdout_past_the_cap_fails_and_stdout_at_it_does_not() -> Result<(), GitRunError> {
        assert_eq!(sh("printf 1234").cap(4).run(LIMIT)?.stdout, "1234");
        assert!(matches!(
            sh("printf 12345").cap(4).run(LIMIT),
            Err(GitRunError::TooLarge(4))
        ));

        Ok(())
    }

    #[test]
    fn a_git_call_is_metered() {
        let before = ob_meter::JobUse::now().children;
        let text = git_text(Path::new("."), &["--version"], LIMIT);

        assert!(text.is_some_and(|text| text.starts_with("git version")));
        assert!(ob_meter::JobUse::now().children > before);
    }
}
