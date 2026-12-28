//! A time limit on a child and everything it starts.

use std::process::{Child, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};

/// How long a child past its limit has to clean up before the group is killed.
const GRACE: Duration = Duration::from_secs(1);

const POLL: Duration = Duration::from_millis(5);

/// Waits for a child that leads its own process group (`process_group(0)`). Past `limit` the group gets TERM, then KILL,
/// and this is None.
pub(crate) fn wait_group(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let group = Pid::from_child(child);
    // a group that is already gone is the goal
    let signal = |signal| kill_process_group(group, signal).unwrap_or_default();
    let mut asked = None;
    let status = ob_spawn::wait_or_terminate(child, limit, GRACE, |_| {
        asked = Some(Instant::now());
        signal(Signal::TERM);
    });

    if let Some(asked) = asked.filter(|_| status.is_none()) {
        // the leader can end first, and the rest of the group keeps its time to clean up
        while test_kill_process_group(group).is_ok() && asked.elapsed() < GRACE {
            thread::park_timeout(POLL);
        }
        signal(Signal::KILL);
    }

    status
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};

    use super::*;

    #[test]
    fn a_grandchild_gets_to_clean_up_after_the_leader_ends() {
        let mut child = Command::new("sh")
            .args([
                "-c",
                "(trap 'sleep 0.1; echo clean; exit' TERM; sleep 30 & wait) & wait",
            ])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh");
        let mut out = child.stdout.take().expect("piped");
        let mut said = String::new();

        assert_eq!(wait_group(&mut child, Duration::from_millis(200)), None);
        out.read_to_string(&mut said).expect("read");
        assert_eq!(said, "clean\n");
    }

    #[test]
    fn a_timed_out_group_takes_its_grandchildren_with_it() {
        // the grandchild ignores TERM and holds the pipe, so the read ends early only after a group KILL
        let mut child = Command::new("sh")
            .args(["-c", "(trap '' TERM; exec sleep 30) & wait"])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh");
        let mut out = child.stdout.take().expect("piped");
        let started = Instant::now();

        assert_eq!(wait_group(&mut child, Duration::from_millis(200)), None);
        out.read_to_end(&mut Vec::new()).expect("read");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
