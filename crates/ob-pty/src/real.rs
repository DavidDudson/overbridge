//! The native backend over `portable-pty`.
//!
//! `portable-pty` opens the terminal and starts the child in its own session (`setsid`), so the
//! child's pid is also its process group and one signal reaches a dev-shell wrapper and the agent under it.

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rustix::process::{Pid, Signal as Sig, kill_process_group};

use crate::backend::{Backend, Control, ExitInfo, Signal, Spawned, Waiter};
use crate::error::Failure;
use crate::spec::{Size, Spawn};

#[derive(Debug, Clone, Copy, Default)]
pub struct NativePty;

const fn pty_size(size: Size) -> PtySize {
    PtySize {
        rows: size.rows,
        cols: size.cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

struct Native {
    master: Box<dyn MasterPty + Send>,
    group: Option<Pid>,
}

impl Control for Native {
    fn resize(&self, size: Size) -> Result<(), Failure> {
        self.master
            .resize(pty_size(size))
            .map_err(|err| Failure::Io(std::io::Error::other(err.to_string())))
    }

    fn signal(&self, signal: Signal) -> Result<(), Failure> {
        let Some(group) = self.group else {
            return Err(Failure::Ended);
        };
        let sig = match signal {
            Signal::Term => Sig::TERM,
            Signal::Kill => Sig::KILL,
        };
        // a group that is already gone is the outcome the caller wanted
        match kill_process_group(group, sig) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => Ok(()),
            Err(err) => Err(Failure::Io(err.into())),
        }
    }
}

/// `portable-pty` reports `strsignal` text ("Terminated"); the supervisor policy and the TS side use `SIGTERM`.
fn signal_name(text: &str) -> String {
    match text {
        "Hangup" => "SIGHUP",
        "Interrupt" => "SIGINT",
        "Quit" => "SIGQUIT",
        "Aborted" | "Abort trap" => "SIGABRT",
        "Killed" => "SIGKILL",
        "Segmentation fault" => "SIGSEGV",
        "Broken pipe" => "SIGPIPE",
        "Terminated" => "SIGTERM",
        "User defined signal 1" => "SIGUSR1",
        "User defined signal 2" => "SIGUSR2",
        other => other,
    }
    .to_owned()
}

struct Reap(Box<dyn Child + Send + Sync>);

impl Waiter for Reap {
    fn wait(mut self: Box<Self>) -> ExitInfo {
        self.0.wait().map_or(
            ExitInfo {
                code: None,
                signal: None,
            },
            |status| ExitInfo {
                code: i32::try_from(status.exit_code()).ok(),
                signal: status.signal().map(signal_name),
            },
        )
    }
}

impl Backend for NativePty {
    fn spawn(&self, spec: &Spawn, size: Size) -> Result<Spawned, Failure> {
        let program = spec.program()?;
        let fail = |err: &dyn std::fmt::Display| Failure::Spawn {
            program: program.to_owned(),
            reason: err.to_string(),
        };
        let pair = native_pty_system()
            .openpty(pty_size(size))
            .map_err(|err| fail(&err))?;
        let mut cmd = CommandBuilder::new(program);
        for arg in spec.argv.iter().skip(1) {
            cmd.arg(arg);
        }
        cmd.cwd(&spec.cwd);
        // the host may hold its parent session's markers; the spec's own env follows and wins
        for (name, _value) in std::env::vars_os() {
            if name.to_str().is_some_and(ob_spawn::is_session_marker) {
                cmd.env_remove(name);
            }
        }
        for (key, value) in &spec.env {
            cmd.env(key, value);
        }
        let child = pair.slave.spawn_command(cmd).map_err(|err| fail(&err))?;
        // the child holds the only slave end the host needs: with ours closed, the master reads EOF when it exits
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().map_err(|err| fail(&err))?;
        let writer = pair.master.take_writer().map_err(|err| fail(&err))?;
        let pid = child.process_id();
        let group = pid
            .and_then(|raw_pid| i32::try_from(raw_pid).ok())
            .and_then(Pid::from_raw);

        Ok(Spawned {
            pid,
            reader,
            writer,
            control: Box::new(Native {
                master: pair.master,
                group,
            }),
            waiter: Box::new(Reap(child)),
        })
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::signal_name;

    #[rstest]
    #[case("Terminated", "SIGTERM")]
    #[case("Hangup", "SIGHUP")]
    #[case("Killed", "SIGKILL")]
    #[case("User defined signal 2", "SIGUSR2")]
    #[case("Signal 64", "Signal 64")]
    fn names_signals_the_way_the_policy_reads_them(#[case] text: &str, #[case] want: &str) {
        assert_eq!(signal_name(text), want, "name");
    }
}
