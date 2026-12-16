//! Running one multiplexer command.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What one command printed and whether it succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExecResult {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl ExecResult {
    pub fn success(stdout: &str) -> Self {
        Self {
            ok: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    pub fn failure(stderr: &str) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }
}

/// Runs one multiplexer command; tests pass a fake to see the calls without a session.
pub trait Exec {
    fn run(&self, cmd: &[String]) -> ExecResult;
}

/// Runs the command as a child process with a time limit. A missing binary or a timeout reads as a failed call, the
/// same as running outside a session.
#[derive(Debug, Clone, Copy)]
pub struct SystemExec {
    pub timeout: Duration,
}

impl Default for SystemExec {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
        }
    }
}

fn drain(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // a read error leaves what arrived so far, which is all a failed call needs
        pipe.read_to_end(&mut buf).unwrap_or_default();
        String::from_utf8_lossy(&buf).into_owned()
    })
}

impl Exec for SystemExec {
    fn run(&self, cmd: &[String]) -> ExecResult {
        let Some((program, args)) = cmd.split_first() else {
            return ExecResult::failure("empty command");
        };

        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            return ExecResult::failure("");
        };

        let out = child.stdout.take().map(drain);
        let err = child.stderr.take().map(drain);
        let deadline = Instant::now() + self.timeout;

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "bounded poll of a child under a hard time limit; std has no timed wait"
                    )]
                    std::thread::sleep(Duration::from_millis(2));
                }
                // timed out or unreadable: stop the child so the pipes close
                _ => {
                    child.kill().unwrap_or_default();
                    child.wait().unwrap_or_default();
                    break None;
                }
            }
        };

        let stdout = out.and_then(|h| h.join().ok()).unwrap_or_default();
        let stderr = err.and_then(|h| h.join().ok()).unwrap_or_default();

        ExecResult {
            ok: status.is_some_and(|s| s.success()),
            stdout,
            stderr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn captures_output_and_status() {
        let exec = SystemExec::default();
        assert_eq!(
            exec.run(&argv(&["sh", "-c", "printf out; printf err >&2"])),
            ExecResult {
                ok: true,
                stdout: "out".to_owned(),
                stderr: "err".to_owned()
            }
        );
        assert!(!exec.run(&argv(&["sh", "-c", "exit 3"])).ok);
    }

    #[test]
    fn a_missing_binary_is_a_failed_call() {
        assert_eq!(
            SystemExec::default().run(&argv(&["/nonexistent/ob-mux-test"])),
            ExecResult::failure("")
        );
        assert_eq!(
            SystemExec::default().run(&[]),
            ExecResult::failure("empty command")
        );
    }

    #[test]
    fn a_slow_command_is_stopped_at_the_limit() {
        let exec = SystemExec {
            timeout: Duration::from_millis(50),
        };
        let started = Instant::now();
        assert!(!exec.run(&argv(&["sleep", "5"])).ok);
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the limit stops the child"
        );
    }
}
