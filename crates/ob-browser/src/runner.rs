//! The real [`Runner`]: a compositor's control program run with a time limit.

use std::process::Command;
use std::time::Duration;

use crate::compositor::{CompositorError, Runner};

/// How long a control program may take before it is killed.
pub const DEFAULT_RUNNER_LIMIT_MS: u64 = 2_000;

/// Runs `hyprctl`, `swaymsg`, `i3-msg` or `xdotool`; a program that fails or runs past its limit is an error.
#[derive(Clone, Copy, Debug)]
pub struct CommandRunner {
    limit: Duration,
}

impl CommandRunner {
    #[must_use]
    pub const fn new(limit: Duration) -> Self {
        Self { limit }
    }
}

impl Default for CommandRunner {
    fn default() -> Self {
        Self::new(Duration::from_millis(DEFAULT_RUNNER_LIMIT_MS))
    }
}

impl Runner for CommandRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
        let got = ob_spawn::capture(Command::new(program).args(args), self.limit)
            .map_err(|error| CompositorError(format!("{program}: {error}")))?;

        if got.success {
            Ok(())
        } else {
            Err(CompositorError(format!("{program}: {}", got.stderr)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn run(program: &str, args: &[&str], limit_ms: u64) -> Result<(), CompositorError> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();

        CommandRunner::new(Duration::from_millis(limit_ms)).run(program, &args)
    }

    #[test]
    fn a_program_that_succeeds_is_ok() {
        assert_eq!(run("true", &[], 5_000), Ok(()));
    }

    #[test]
    fn a_failing_program_reports_its_stderr() {
        assert_eq!(
            run("sh", &["-c", "echo no window >&2; exit 1"], 5_000),
            Err(CompositorError("sh: no window".to_owned()))
        );
    }

    #[test]
    fn a_missing_program_is_an_error_naming_it() {
        let error = run("overbridge-no-such-program", &[], 5_000).unwrap_err();

        assert_eq!(error.0.starts_with("overbridge-no-such-program: "), true);
    }

    #[test]
    fn a_program_past_its_limit_is_killed() {
        let error = run("sleep", &["30"], 50).unwrap_err();

        assert_eq!(error.0.contains("timed out"), true);
    }
}
