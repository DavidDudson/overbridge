//! The one bounded wait for a child process, as `std` has no timed wait.
//!
//! A grandchild can hold a pipe open after its parent is gone, so a kill alone does not end a reader. Read a child's
//! output through [`run`], [`capture`], [`capture_group`] or [`output_capped`].

mod agent_env;
mod program;

pub use agent_env::{APP_WINDOW_VAR, is_session_marker, scrub_command, scrub_env};
pub use program::{find_program, is_executable};

use std::io::{ErrorKind, Read, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);

/// The least time the pipes get to close once the child has exited, however close to its limit it did.
const DRAIN_MIN: Duration = Duration::from_millis(100);

/// How long what is left in the pipes may take to read once the wait is decided.
const DRAIN_GRACE: Duration = Duration::from_millis(200);

fn pause() {
    thread::park_timeout(POLL);
}

/// Past `limit`, or if it cannot be polled, the child is killed and reaped and this is None.
pub fn wait_within(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let status = poll_for(child, limit);

    if status.is_none() {
        drop(child.kill());
        drop(child.wait());
    }

    status
}

/// [`wait_within`], but past `limit` `terminate` asks the child (its pid) to stop and it has `grace` to clean up before the
/// kill. None even when it then exits 0.
pub fn wait_or_terminate(
    child: &mut Child,
    limit: Duration,
    grace: Duration,
    terminate: impl FnOnce(u32),
) -> Option<ExitStatus> {
    let status = poll_for(child, limit);

    if status.is_none() {
        terminate(child.id());
        wait_within(child, grace);
    }

    status
}

/// None past `limit` or when the child cannot be polled; it is left running.
fn poll_for(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < limit => pause(),
            _ => return None,
        }
    }
}

/// How often a child that may run for minutes is asked whether to stop.
const STOP_POLL: Duration = Duration::from_millis(50);

/// Run `command` with no stdin and both outputs captured, killed as soon as `stop` is set. A killed child's status
/// carries the signal.
///
/// # Errors
/// The program could not start or be waited on.
pub fn output_unless(command: &mut Command, stop: &AtomicBool) -> std::io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let start = Instant::now();
    let stdout = Drain::start(child.stdout.take(), u64::MAX);
    let stderr = Drain::start(child.stderr.take(), u64::MAX);
    let status = loop {
        if stop.load(Ordering::Relaxed) {
            drop(child.kill());

            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::park_timeout(STOP_POLL);
    };
    let window = start.elapsed().saturating_add(DRAIN_GRACE);
    stdout.done_within(start, window);
    stderr.done_within(start, window);

    Ok(Output {
        status,
        stdout: stdout.take(),
        stderr: stderr.take(),
    })
}

/// Output is trimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// A holder that keeps writing is read only while someone wants the bytes.
fn keep(mut pipe: impl Read, sink: &Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0; 8192];

    while Arc::strong_count(sink) > 1 {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => sink
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(chunk.get(..read).unwrap_or_default()),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

/// Reads a pipe on its own thread, so a full one never stalls the child, and keeps what it has read so far.
struct Drain {
    bytes: Arc<Mutex<Vec<u8>>>,
    reader: thread::JoinHandle<()>,
}

impl Drain {
    /// Reads at most `cap` bytes, then closes the pipe.
    fn start<Pipe: Read + Send + 'static>(pipe: Option<Pipe>, cap: u64) -> Self {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&bytes);
        let reader = thread::spawn(move || {
            if let Some(open) = pipe {
                keep(open.take(cap), &sink);
            }
        });

        Self { bytes, reader }
    }

    /// Whether the pipe closed before `window` since `start` ran out.
    fn done_within(&self, start: Instant, window: Duration) -> bool {
        while !self.reader.is_finished() && start.elapsed() < window {
            pause();
        }

        self.reader.is_finished()
    }

    fn take(self) -> Vec<u8> {
        std::mem::take(&mut *self.bytes.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Which processes a run takes with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// The caller's group: only the child is killed past the limit. A held stderr alone is not a timeout.
    Shared,
    /// Its own group, killed whole past the limit, so no grandchild outlives a late run.
    Own,
    /// Its own group, killed whole as soon as the child is done, late or not.
    Swept,
}

/// A run that started and was reaped.
#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    /// The child outlived the limit, or a pipe the caller needs was still held at it.
    pub timed_out: bool,
    /// What was read; partial when `timed_out`.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// std signals one pid only, and the group id is the child's.
fn kill_group(leader: u32) {
    drop(
        Command::new("kill")
            .args(["-KILL", "--", &format!("-{leader}")])
            .stderr(Stdio::null())
            .status(),
    );
}

/// Runs `command` with `input` on stdin (none when empty) and both outputs captured, back soon after `limit` at the
/// latest.
///
/// # Errors
/// The program could not start or be reaped.
pub fn run(
    command: &mut Command,
    input: &[u8],
    limit: Duration,
    group: Group,
) -> std::io::Result<Finished> {
    run_capped(command, piped(input), input, limit, group, u64::MAX)
}

fn piped(input: &[u8]) -> Stdio {
    if input.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    }
}

fn run_capped(
    command: &mut Command,
    stdin: Stdio,
    input: &[u8],
    limit: Duration,
    group: Group,
    stdout_cap: u64,
) -> std::io::Result<Finished> {
    if group != Group::Shared {
        command.process_group(0);
    }
    let start = Instant::now();
    let mut child = command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = Drain::start(child.stdout.take(), stdout_cap);
    let stderr = Drain::start(child.stderr.take(), u64::MAX);

    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_vec();
        // a child that exits before it reads closes the pipe: its status says why
        thread::spawn(move || drop(stdin.write_all(&input)));
    }
    let exited = poll_for(&mut child, limit);
    let mut timed_out = exited.is_none();
    let status = if let Some(status) = exited {
        status
    } else {
        if group != Group::Shared {
            kill_group(child.id());
        }
        // the group kill spawns a program, which can fail, and the wait below has no limit
        drop(child.kill());
        child.wait()?
    };

    if group == Group::Swept && !timed_out {
        kill_group(child.id());
    }

    if group != Group::Swept && !timed_out {
        let window = limit.max(start.elapsed().saturating_add(DRAIN_MIN));
        timed_out = !stdout.done_within(start, window)
            || (group == Group::Own && !stderr.done_within(start, window));

        if timed_out && group == Group::Own {
            kill_group(child.id());
        }
    }
    let window = start.elapsed().saturating_add(DRAIN_GRACE);
    stdout.done_within(start, window);
    stderr.done_within(start, window);

    Ok(Finished {
        status,
        timed_out,
        stdout: stdout.take(),
        stderr: stderr.take(),
    })
}

fn trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn finished(
    command: &mut Command,
    limit: Duration,
    group: Group,
    stdout_cap: u64,
) -> std::io::Result<Output> {
    finished_reading(command, Stdio::null(), limit, group, stdout_cap)
}

fn finished_reading(
    command: &mut Command,
    stdin: Stdio,
    limit: Duration,
    group: Group,
    stdout_cap: u64,
) -> std::io::Result<Output> {
    let program = command.get_program().to_string_lossy().into_owned();
    let done = run_capped(command, stdin, &[], limit, group, stdout_cap)?;

    if done.timed_out {
        return Err(std::io::Error::new(
            ErrorKind::TimedOut,
            format!("{program} timed out after {}s", limit.as_secs()),
        ));
    }

    Ok(Output {
        status: done.status,
        stdout: done.stdout,
        stderr: done.stderr,
    })
}

fn captured(output: &Output) -> Captured {
    Captured {
        success: output.status.success(),
        stdout: trimmed(&output.stdout),
        stderr: trimmed(&output.stderr),
    }
}

/// [`capture`] with the exit status and the output bytes untouched.
///
/// # Errors
/// As [`capture`].
pub fn output_within(command: &mut Command, limit: Duration) -> std::io::Result<Output> {
    finished(command, limit, Group::Shared, u64::MAX)
}

/// [`output_within`] with `stdin` as the child's fd 0, for a file or folder handle it inherits.
///
/// # Errors
/// As [`capture`].
pub fn output_reading(
    command: &mut Command,
    stdin: impl Into<Stdio>,
    limit: Duration,
) -> std::io::Result<Output> {
    finished_reading(command, stdin.into(), limit, Group::Shared, u64::MAX)
}

/// [`output_within`] that holds no more than `max_bytes` of stdout.
///
/// # Errors
/// As [`capture`], or the program printed more than `max_bytes` to stdout (`ErrorKind::InvalidData`).
pub fn output_capped(
    command: &mut Command,
    limit: Duration,
    max_bytes: usize,
) -> std::io::Result<Output> {
    // one byte past the cap tells a full output from a cut one
    let cap = u64::try_from(max_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let output = finished(command, limit, Group::Shared, cap)?;

    if output.stdout.len() > max_bytes {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!("stdout passed {max_bytes} bytes"),
        ));
    }

    Ok(output)
}

/// Runs with no stdin and both outputs captured.
///
/// # Errors
/// The program could not start, or it or a holder of its stdout ran past `limit` (`ErrorKind::TimedOut`).
pub fn capture(command: &mut Command, limit: Duration) -> std::io::Result<Captured> {
    output_within(command, limit).map(|output| captured(&output))
}

/// [`capture`] in its own process group, killed whole past `limit` so no grandchild outlives it.
///
/// # Errors
/// As [`capture`].
pub fn capture_group(command: &mut Command, limit: Duration) -> std::io::Result<Captured> {
    finished(command, limit, Group::Own, u64::MAX).map(|output| captured(&output))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::child_runs_on("child-runs-on", "sleep 60 & echo $! > \"$0\"; wait")]
    #[case::child_exits("child-exits", "sleep 60 & echo $! > \"$0\"")]
    fn a_group_past_its_limit_takes_the_grandchild_with_it(
        #[case] name: &str,
        #[case] script: &str,
    ) {
        let file = std::env::temp_dir().join(format!("ob-spawn-{name}-{}", std::process::id()));
        let mut command = Command::new("sh");
        command.args(["-c", script]).arg(&file);

        let err = capture_group(&mut command, Duration::from_millis(500)).unwrap_err();

        assert_eq!(err.kind(), ErrorKind::TimedOut);
        let pid = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        // the orphan is reaped by its new parent shortly after the kill
        let alive = || {
            Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        let start = Instant::now();
        while alive() && start.elapsed() < Duration::from_secs(5) {
            pause();
        }

        assert!(!alive());
    }

    #[rstest]
    #[case("true", Some(true))]
    #[case("false", Some(false))]
    fn returns_the_exit_status(#[case] program: &str, #[case] success: Option<bool>) {
        let mut child = Command::new(program).spawn().unwrap();

        assert_eq!(
            wait_within(&mut child, Duration::from_secs(10)).map(|status| status.success()),
            success
        );
    }

    #[test]
    fn a_command_past_its_limit_is_a_timeout() {
        let mut command = Command::new("sleep");
        command.arg("60");

        let err = output_within(&mut command, Duration::from_millis(20)).unwrap_err();

        assert_eq!(err.kind(), ErrorKind::TimedOut);
    }

    #[test]
    fn captures_both_outputs_trimmed_and_the_exit() {
        let mut shell = Command::new("sh");
        shell.args(["-c", "echo ' out '; echo err >&2; exit 3"]);
        let got = capture(&mut shell, Duration::from_secs(10)).unwrap();

        assert_eq!(
            got,
            Captured {
                success: false,
                stdout: "out".to_owned(),
                stderr: "err".to_owned()
            }
        );

        let mut slow = Command::new("sleep");
        slow.arg("30");
        let late = capture(&mut slow, Duration::from_millis(30)).unwrap_err();

        assert_eq!(
            (late.kind(), late.to_string()),
            (ErrorKind::TimedOut, "sleep timed out after 0s".to_owned())
        );
    }

    #[rstest]
    #[case::stdout_held("sleep 20 2>/dev/null & echo out", None)]
    #[case::stderr_held("sleep 20 >/dev/null & echo out", Some("out"))]
    fn a_grandchild_holding_a_pipe_does_not_outlast_the_limit(
        #[case] script: &str,
        #[case] stdout: Option<&str>,
    ) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let start = Instant::now();

        let got = capture(&mut command, Duration::from_millis(500));

        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(got.ok().map(|done| done.stdout).as_deref(), stdout);
    }

    #[test]
    fn a_swept_run_keeps_the_output_of_a_child_that_left_a_grandchild() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 20 & cat"]);
        let start = Instant::now();

        let done = run(&mut command, b"in", Duration::from_secs(30), Group::Swept).unwrap();

        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(
            (done.status.success(), done.timed_out, done.stdout),
            (true, false, b"in".to_vec())
        );
    }

    #[test]
    fn a_stopped_run_does_not_wait_for_a_grandchild() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 20 & echo out"]);
        let start = Instant::now();

        let done = output_unless(&mut command, &AtomicBool::new(false)).unwrap();

        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(done.stdout, b"out\n".to_vec());
    }

    #[rstest]
    #[case::at_the_cap("printf abcd", Ok(b"abcd".to_vec()))]
    #[case::over_the_cap("printf abcde", Err(ErrorKind::InvalidData))]
    #[case::endless("yes", Err(ErrorKind::InvalidData))]
    fn a_capped_output_refuses_more_than_its_cap(
        #[case] script: &str,
        #[case] expected: Result<Vec<u8>, ErrorKind>,
    ) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);

        let got = output_capped(&mut command, Duration::from_secs(10), 4);

        assert_eq!(
            got.map(|done| done.stdout).map_err(|err| err.kind()),
            expected
        );
    }

    #[test]
    fn kills_and_reaps_a_child_past_the_limit() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();

        assert_eq!(wait_within(&mut child, Duration::from_millis(30)), None);
        assert!(child.try_wait().unwrap().is_some());
    }
}
