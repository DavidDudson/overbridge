//! Running one multiplexer command.

use std::io::{Read, Write as _};
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_spawn::wait_within;

/// What one command printed and whether it succeeded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    #[must_use]
    pub fn success(stdout: &str) -> Self {
        Self {
            ok: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    #[must_use]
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
    fn run(&self, cmd: &[String]) -> Outcome;

    /// Run `cmd` on the user's terminal, which it takes over until it ends: its exit code. A fake that has no terminal
    /// runs it like any other command, so a failure is 1.
    fn attach(&self, cmd: &[String]) -> i32 {
        i32::from(!self.run(cmd).ok)
    }
}

/// Runs the command as a child process with a time limit. A missing binary or a timeout reads as a failed call, the
/// same as running outside a session.
#[derive(Debug, Clone, Copy)]
pub struct System {
    pub timeout: Duration,
}

impl Default for System {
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

impl Exec for System {
    /// No time limit: the user ends it.
    fn attach(&self, cmd: &[String]) -> i32 {
        let Some((program, args)) = cmd.split_first() else {
            return 1;
        };

        let mut command = Command::new(program);

        match ob_spawn::scrub_command(&mut command).args(args).status() {
            // a child ended by a signal exits as a shell reports it
            Ok(status) => status
                .code()
                .or_else(|| status.signal().map(|signal| signal.saturating_add(128)))
                .unwrap_or(1),
            Err(fault) => {
                drop(writeln!(
                    std::io::stderr(),
                    "overbridge: could not run {program}: {fault}"
                ));

                1
            }
        }
    }

    fn run(&self, cmd: &[String]) -> Outcome {
        let Some((program, args)) = cmd.split_first() else {
            return Outcome::failure("empty command");
        };

        let mut command = Command::new(program);
        let Ok(mut child) = ob_spawn::scrub_command(&mut command)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            return Outcome::failure("");
        };

        let out = child.stdout.take().map(drain);
        let err = child.stderr.take().map(drain);
        let status = wait_within(&mut child, self.timeout);

        let stdout = out
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let stderr = err
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();

        Outcome {
            ok: status.is_some_and(|status| status.success()),
            stdout,
            stderr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::time::Instant;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn captures_output_and_status() {
        let exec = System::default();
        assert_eq!(
            exec.run(&argv(&["sh", "-c", "printf out; printf err >&2"])),
            Outcome {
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
            System::default().run(&argv(&["/nonexistent/ob-mux-test"])),
            Outcome::failure("")
        );
        assert_eq!(
            System::default().run(&[]),
            Outcome::failure("empty command")
        );
    }

    #[test]
    fn a_slow_command_is_stopped_at_the_limit() {
        let exec = System {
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
