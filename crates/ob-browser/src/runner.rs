//! The real [`Runner`]: a compositor's control program run with a time limit.

use std::process::Command;
use std::time::Duration;

use crate::compositor::{CompositorError, Runner};

/// How long a control program may take before it is killed.
pub const DEFAULT_RUNNER_LIMIT_MS: u64 = 2_000;

/// Runs `hyprctl`, `swaymsg`, `i3-msg`, `xdotool` or `osascript`; a program that fails or runs past its limit is an error.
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

/// Whether a program that exited 0 still said no: `hyprctl` prints `ok` per command and an error otherwise, and
/// `swaymsg` and `i3-msg` print a reply with `"success": false`.
fn refused(program: &str, stdout: &str) -> bool {
    let compact: String = stdout
        .chars()
        .filter(|part| !part.is_whitespace())
        .collect();

    if program == "hyprctl" {
        stdout.lines().any(|line| {
            let line = line.trim();

            !line.is_empty() && line != "ok"
        })
    } else {
        compact.contains("\"success\":false")
    }
}

impl Runner for CommandRunner {
    fn run(&mut self, program: &str, args: &[String]) -> Result<(), CompositorError> {
        let got = ob_spawn::capture(Command::new(program).args(args), self.limit)
            .map_err(|error| CompositorError(format!("{program}: {error}")))?;

        let reason = if got.stderr.is_empty() {
            got.stdout.as_str()
        } else {
            got.stderr.as_str()
        };

        if !got.success {
            Err(CompositorError(format!("{program}: {reason}")))
        } else if refused(program, &got.stdout) {
            Err(CompositorError(format!("{program}: {}", got.stdout)))
        } else {
            Ok(())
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
    fn a_program_that_exits_0_but_says_no_is_an_error() {
        assert_eq!(refused("hyprctl", "ok\nok"), false);
        assert_eq!(refused("hyprctl", "Window not found"), true);
        assert_eq!(refused("swaymsg", "[ { \"success\": true } ]"), false);
        assert_eq!(
            refused("i3-msg", "[{\"success\":false,\"error\":\"No window\"}]"),
            true
        );
        assert_eq!(refused("xdotool", ""), false);
    }

    #[test]
    fn an_error_with_no_stderr_falls_back_to_stdout() {
        assert_eq!(
            run("sh", &["-c", "echo bad window; exit 2"], 5_000),
            Err(CompositorError("sh: bad window".to_owned()))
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
