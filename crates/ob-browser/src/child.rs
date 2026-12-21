//! The real browser process: a program spawned in a process group of its own and ended by group.

use std::os::unix::process::CommandExt as _;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use ob_fs::{Pace as _, SystemPace};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};

use crate::driver::{Process, ProcessError};
use crate::launch::BROWSER_TMPDIR;

/// Time the browser gets to leave after SIGTERM before SIGKILL, and after SIGKILL before giving up.
const TERM_GRACE_MS: u64 = 5_000;
const KILL_GRACE_MS: u64 = 2_000;
const POLL_MS: u64 = 50;

/// A program to spawn and the child it became.
#[derive(Debug)]
pub struct ChildProcess {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    child: Option<Child>,
    own_group: bool,
}

impl ChildProcess {
    #[must_use]
    pub const fn new(program: String, args: Vec<String>, env: Vec<(String, String)>) -> Self {
        Self {
            program,
            args,
            env,
            child: None,
            own_group: true,
        }
    }

    /// Keeps the browser in this process's group, so ending the group ends both. The holder uses it: its own group is
    /// the one `browser close` signals.
    #[must_use]
    pub const fn in_parent_group(mut self) -> Self {
        self.own_group = false;
        self
    }

    /// Lets go of the child without ending it: the browser outlives the process that started it.
    pub fn release(&mut self) {
        self.child = None;
    }

    /// Starts the browser with CDP's pipe: the browser reads requests on fd 3 and writes on fd 4, which this process
    /// holds the other ends of. Safe Rust cannot place a fd number, so `sh` does it (`3<&0 4>&1`) before it `exec`s
    /// the program, with stdin and stdout of the program on /dev/null.
    ///
    /// # Errors
    ///
    /// The program could not be spawned.
    pub fn launch_piped(&mut self) -> Result<(u32, ChildStdin, ChildStdout), ProcessError> {
        if !self.args.iter().any(|arg| arg == "--remote-debugging-pipe") {
            return Err(ProcessError(
                "the browser would never read its pipe without --remote-debugging-pipe".to_owned(),
            ));
        }

        let mut command = Command::new("sh");

        command
            .args(["-c", "exec \"$0\" \"$@\" 3<&0 4>&1 0</dev/null 1>/dev/null"])
            .arg(&self.program)
            .args(&self.args);

        let (pid, pipe) = self.spawn(&mut command, true)?;

        pipe.ok_or_else(|| ProcessError("the browser's pipe was not opened".to_owned()))
            .map(|(input, output)| (pid, input, output))
    }

    fn spawn(
        &mut self,
        command: &mut Command,
        piped: bool,
    ) -> Result<(u32, Option<(ChildStdin, ChildStdout)>), ProcessError> {
        if let Some(pid) = self.child.as_ref().map(Child::id) {
            self.terminate(pid);
        }

        let pipe_mode = if piped { Stdio::piped } else { Stdio::null };
        if self.own_group {
            command.process_group(0);
        }

        let mut child = command
            .env("TMPDIR", BROWSER_TMPDIR)
            .envs(self.env.iter().map(|(key, value)| (key, value)))
            .stdin(pipe_mode())
            .stdout(pipe_mode())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| ProcessError(format!("{}: {error}", self.program)))?;
        let pid = child.id();
        let pipe = child.stdin.take().zip(child.stdout.take());

        self.child = Some(child);

        Ok((pid, pipe))
    }

    fn exited(&mut self) -> bool {
        self.child
            .as_mut()
            .is_none_or(|child| child.try_wait().map_or(true, |status| status.is_some()))
    }

    /// Waits until the leader is reaped and no member of its group is left, or the grace is over.
    fn wait_gone(&mut self, pid: u32, grace_ms: u64) -> bool {
        let mut waited = 0;

        while (group_alive(pid) || !self.exited()) && waited < grace_ms {
            SystemPace.pause(Duration::from_millis(POLL_MS));
            waited = waited.saturating_add(POLL_MS);
        }

        self.exited() && !group_alive(pid)
    }
}

fn group_alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .is_some_and(|group| test_kill_process_group(group).is_ok())
}

fn signal_group(pid: u32, signal: Signal) {
    if let Some(group) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        // a group that is already gone is the goal
        kill_process_group(group, signal).unwrap_or_default();
    }
}

impl Process for ChildProcess {
    fn launch(&mut self) -> Result<u32, ProcessError> {
        if self.args.iter().any(|arg| arg == "--remote-debugging-pipe") {
            return Err(ProcessError(
                "--remote-debugging-pipe needs launch_piped, which hands back the pipe".to_owned(),
            ));
        }

        self.spawn(Command::new(&self.program).args(&self.args), false)
            .map(|(pid, _)| pid)
    }

    fn alive(&mut self, _pid: u32) -> bool {
        !self.exited()
    }

    fn terminate(&mut self, pid: u32) {
        signal_group(pid, Signal::TERM);

        if !self.wait_gone(pid, TERM_GRACE_MS) {
            signal_group(pid, Signal::KILL);
            self.wait_gone(pid, KILL_GRACE_MS);
        }

        self.child = None;
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        if let Some(pid) = self.child.as_ref().map(Child::id) {
            self.terminate(pid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launched_program_is_alive_until_terminated_with_its_whole_group() {
        let mut process = ChildProcess::new(
            "sh".to_owned(),
            vec!["-c".to_owned(), "sleep 30 & wait".to_owned()],
            Vec::new(),
        );
        let pid = process.launch().unwrap();

        assert!(process.alive(pid));
        process.terminate(pid);
        assert!(!process.alive(pid));
        assert!(!group_alive(pid), "a member of the group survived");
    }

    #[test]
    fn a_piped_launch_without_the_pipe_flag_is_refused() {
        let mut process = ChildProcess::new("sh".to_owned(), Vec::new(), Vec::new());

        assert_eq!(
            process.launch_piped().map(|(pid, _, _)| pid),
            Err(ProcessError(
                "the browser would never read its pipe without --remote-debugging-pipe".to_owned()
            ))
        );
    }

    #[test]
    fn dropping_the_runner_ends_the_group() {
        let mut process = ChildProcess::new(
            "sh".to_owned(),
            vec!["-c".to_owned(), "sleep 30 & wait".to_owned()],
            Vec::new(),
        );
        let pid = process.launch().unwrap();

        drop(process);

        assert!(!group_alive(pid));
    }

    #[test]
    fn a_second_launch_ends_the_group_of_the_first() {
        let mut process = ChildProcess::new(
            "sh".to_owned(),
            vec!["-c".to_owned(), "sleep 30 & wait".to_owned()],
            Vec::new(),
        );
        let first = process.launch().unwrap();
        let second = process.launch().unwrap();

        assert!(!group_alive(first));
        assert!(group_alive(second));
        process.terminate(second);
    }

    #[test]
    fn a_released_program_keeps_running_when_the_runner_goes() {
        let mut process = ChildProcess::new(
            "sh".to_owned(),
            vec!["-c".to_owned(), "sleep 30 & wait".to_owned()],
            Vec::new(),
        );
        let pid = process.launch().unwrap();

        process.release();
        drop(process);

        assert!(group_alive(pid));
        signal_group(pid, Signal::KILL);
    }

    #[test]
    fn the_pipe_flag_is_refused_until_its_fds_exist() {
        let mut process = ChildProcess::new(
            "true".to_owned(),
            vec!["--remote-debugging-pipe".to_owned()],
            Vec::new(),
        );

        process.launch().unwrap_err();
    }

    #[test]
    fn a_program_that_exits_by_itself_is_not_alive() {
        let mut process = ChildProcess::new("true".to_owned(), Vec::new(), Vec::new());
        let pid = process.launch().unwrap();

        assert!(process.wait_gone(pid, 2_000));
        assert!(!process.alive(pid));
    }

    #[test]
    fn a_missing_program_is_an_error_that_names_it() {
        let mut process = ChildProcess::new(
            "ob-browser-no-such-program".to_owned(),
            Vec::new(),
            Vec::new(),
        );

        assert_eq!(
            process.launch().unwrap_err().0.split(':').next(),
            Some("ob-browser-no-such-program")
        );
    }
}
