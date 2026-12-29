//! The one bounded wait for a child process, as `std` has no timed wait.
//!
//! Callers start their pipe readers before the wait and join them after: a kill closes the pipes and ends them.

mod agent_env;
mod program;

pub use agent_env::{is_session_marker, scrub_command, scrub_env};
pub use program::{find_program, is_executable};

use std::io::Read;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);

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

/// Output is trimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// On its own thread, so a full pipe never stalls the child.
fn drain<Pipe: Read + Send + 'static>(pipe: Option<Pipe>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = pipe {
            drop(open.read_to_end(&mut bytes));
        }

        bytes
    })
}

fn trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

fn text(reader: thread::JoinHandle<Vec<u8>>) -> String {
    trimmed(&reader.join().unwrap_or_default())
}

/// [`capture`] with the exit status and the output bytes untouched.
///
/// # Errors
/// As [`capture`].
pub fn output_within(command: &mut Command, limit: Duration) -> std::io::Result<Output> {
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

    Ok(Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// Runs with no stdin and both outputs captured.
///
/// # Errors
/// The program could not start, or ran past `limit` (`ErrorKind::TimedOut`).
pub fn capture(command: &mut Command, limit: Duration) -> std::io::Result<Captured> {
    let output = output_within(command, limit)?;

    Ok(Captured {
        success: output.status.success(),
        stdout: trimmed(&output.stdout),
        stderr: trimmed(&output.stderr),
    })
}

/// [`capture`] in its own process group, killed whole past `limit` so no grandchild outlives it.
///
/// # Errors
/// As [`capture`].
pub fn capture_group(command: &mut Command, limit: Duration) -> std::io::Result<Captured> {
    let program = command.get_program().to_string_lossy().into_owned();
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let status = poll_for(&mut child, limit);
    let drained = || stdout.is_finished() && stderr.is_finished();

    // a descendant can hold a pipe open after the child is gone
    while status.is_some() && !drained() && start.elapsed() < limit {
        pause();
    }
    let Some(status) = status.filter(|_| drained()) else {
        // std signals one pid only, and the group id is the child's
        drop(
            Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status(),
        );
        drop(child.wait());

        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("{program} timed out after {}s", limit.as_secs()),
        ));
    };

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

        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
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

        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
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
