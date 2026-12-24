//! The one bounded wait for a child process.
//!
//! `std` has no timed wait, so every caller used to hand-roll a `try_wait` poll. Callers keep their own pipe readers: start
//! them before the wait and join them after, since a kill closes the pipes and ends the readers.

mod agent_env;

pub use agent_env::{is_session_marker, scrub_command, scrub_env};

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// How often a waiting child is polled.
const POLL: Duration = Duration::from_millis(5);

/// Wait one poll interval. `std` has no timed child wait, so the loop parks with a timeout and re-checks.
fn pause() {
    thread::park_timeout(POLL);
}

/// The exit status of `child`, waiting at most `limit`. Past the limit, or when the child cannot be polled, it is killed and
/// reaped and the answer is `None`.
pub fn wait_within(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if start.elapsed() < limit => pause(),
            _ => {
                drop(child.kill());
                drop(child.wait());

                return None;
            }
        }
    }
}

/// How often a child that may run for minutes is asked whether to stop.
const STOP_POLL: Duration = Duration::from_millis(50);

/// Run `command` with no stdin and both outputs captured, killed as soon as `stop` is set. A killed child's status carries
/// the signal.
///
/// # Errors
/// The program could not start or be waited on.
pub fn output_unless(command: &mut Command, stop: &AtomicBool) -> std::io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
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

    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// What a captured child printed, trimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Read a pipe to its end on a thread of its own, so a full pipe never stalls the child.
fn drain<Pipe: Read + Send + 'static>(pipe: Option<Pipe>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = pipe {
            drop(open.read_to_end(&mut bytes));
        }

        bytes
    })
}

fn text(reader: thread::JoinHandle<Vec<u8>>) -> String {
    String::from_utf8_lossy(&reader.join().unwrap_or_default())
        .trim()
        .to_owned()
}

/// Run `command` with no stdin and both outputs captured, killed past `limit`.
///
/// # Errors
/// The program could not start, or ran past the limit (`ErrorKind::TimedOut`).
pub fn capture(command: &mut Command, limit: Duration) -> std::io::Result<Captured> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = wait_within(&mut child, limit).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("{program} timed out after {}s", limit.as_secs()),
        )
    })?;

    Ok(Captured {
        success: status.success(),
        stdout: text(stdout),
        stderr: text(stderr),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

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
            (
                std::io::ErrorKind::TimedOut,
                "sleep timed out after 0s".to_owned()
            )
        );
    }

    #[test]
    fn kills_and_reaps_a_child_past_the_limit() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();

        assert_eq!(wait_within(&mut child, Duration::from_millis(30)), None);
        assert!(child.try_wait().unwrap().is_some());
    }
}
