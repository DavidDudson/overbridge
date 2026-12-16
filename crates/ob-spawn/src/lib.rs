//! The one bounded wait for a child process.
//!
//! `std` has no timed wait, so every caller used to hand-roll a `try_wait` poll. Callers keep their own pipe readers: start
//! them before the wait and join them after, since a kill closes the pipes and ends the readers.

use std::process::{Child, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

/// How often a waiting child is polled.
const POLL: Duration = Duration::from_millis(5);

#[expect(
    clippy::disallowed_methods,
    reason = "std has no timed child wait, so a bounded poll on the wall clock is the one real sleep"
)]
fn pause() {
    thread::sleep(POLL);
}

/// The exit status of `child`, waiting at most `limit`. Past the limit, or when the child cannot be polled, it is killed and
/// reaped and the answer is `None`.
pub fn wait_within(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => pause(),
            _ => {
                drop(child.kill());
                drop(child.wait());

                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::process::Command;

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
    fn kills_and_reaps_a_child_past_the_limit() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();

        assert_eq!(wait_within(&mut child, Duration::from_millis(30)), None);
        assert!(child.try_wait().unwrap().is_some());
    }
}
