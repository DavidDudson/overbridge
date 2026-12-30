//! The one way to spawn `gh`: time-limited, metered, with typed failures.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_spawn::Group;

/// One `gh` call.
#[derive(Debug, Clone, Copy)]
pub struct GhCall<'call, Word> {
    /// Without the program.
    pub args: &'call [Word],
    /// The folder to run in; this process's when none.
    pub dir: Option<&'call Path>,
    /// The `PATH` to find and run `gh` with; this process's when none.
    pub path: Option<&'call str>,
    pub input: Option<&'call str>,
    pub limit: Duration,
}

impl<'call, Word> GhCall<'call, Word> {
    #[must_use]
    pub const fn new(args: &'call [Word], limit: Duration) -> Self {
        Self {
            args,
            dir: None,
            path: None,
            input: None,
            limit,
        }
    }

    #[must_use]
    pub const fn in_dir(mut self, dir: &'call Path) -> Self {
        self.dir = Some(dir);
        self
    }

    #[must_use]
    pub const fn with_path(mut self, path: Option<&'call str>) -> Self {
        self.path = path;
        self
    }

    #[must_use]
    pub const fn with_input(mut self, input: Option<&'call str>) -> Self {
        self.input = input;
        self
    }
}

/// Both streams of a run that succeeded, trimmed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GhOutput {
    pub stdout: String,
    pub stderr: String,
}

/// What a run that exited non-zero left behind, trimmed. `gh api graphql` still prints the data it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhExit {
    /// None when a signal ended it.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug)]
pub enum CliError {
    /// `gh` could not start, so GitHub was asked nothing.
    Spawn(std::io::Error),
    TimedOut(Duration),
    /// The branch has no pull request.
    NoPullRequest(Box<GhExit>),
    Failed(Box<GhExit>),
}

impl CliError {
    /// What a failed run exited with.
    #[must_use]
    pub fn exit(&self) -> Option<&GhExit> {
        match self {
            Self::NoPullRequest(exit) | Self::Failed(exit) => Some(exit),
            Self::Spawn(_) | Self::TimedOut(_) => None,
        }
    }
}

/// Why it could not run or finish, else what `gh` wrote to stderr.
impl std::fmt::Display for CliError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(why) => why.fmt(out),
            Self::TimedOut(limit) => write!(out, "gh timed out after {}s", limit.as_secs()),
            Self::NoPullRequest(exit) | Self::Failed(exit) => out.write_str(&exit.stderr),
        }
    }
}

impl std::error::Error for CliError {}

pub trait GhRunner {
    /// Runs with both streams captured.
    ///
    /// # Errors
    /// It could not start, ran past its limit or exited non-zero.
    fn run<Word: AsRef<str>>(&self, call: &GhCall<'_, Word>) -> Result<GhOutput, CliError>;

    /// Runs with this process's stdout and stderr, so a failure's text is not seen here; the exit code.
    ///
    /// # Errors
    /// It could not start or ran past its limit.
    fn attached<Word: AsRef<str>>(&self, call: &GhCall<'_, Word>) -> Result<Option<i32>, CliError>;
}

/// The `gh` binary.
#[derive(Debug, Clone, Copy)]
pub struct GhProcess {
    program: &'static str,
}

impl Default for GhProcess {
    fn default() -> Self {
        Self { program: "gh" }
    }
}

impl GhProcess {
    fn command<Word: AsRef<str>>(self, call: &GhCall<'_, Word>) -> Command {
        ob_meter::spawns::site(self.program.as_ref(), call.args.iter().map(AsRef::as_ref));
        let mut command = Command::new(self.program);

        command.args(call.args.iter().map(AsRef::as_ref));
        if let Some(dir) = call.dir {
            command.current_dir(dir);
        }
        if let Some(path) = call.path {
            command.env("PATH", path);
        }
        command
    }

    /// Runs with both streams captured byte for byte; a non-zero exit is an answer.
    ///
    /// # Errors
    /// It could not start or ran past its limit.
    pub fn run_bytes<Word: AsRef<str>>(
        &self,
        call: &GhCall<'_, Word>,
    ) -> Result<GhBytes, CliError> {
        let input = call.input.map_or(&[][..], str::as_bytes);
        let done = ob_spawn::run(&mut self.command(call), input, call.limit, Group::Shared)
            .map_err(CliError::Spawn)?;
        if done.timed_out {
            return Err(timed_out(call));
        }
        let failed = (!done.status.success()).then(|| text(&done.stderr));

        ob_meter::gh::ran(call.args, failed.as_deref());

        Ok(GhBytes {
            code: done.status.code(),
            stdout: done.stdout,
            stderr: done.stderr,
        })
    }
}

/// A finished run with its streams as written.
#[derive(Debug, Clone)]
pub struct GhBytes {
    /// The exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    /// Standard output.
    pub stdout: Vec<u8>,
    /// Standard error.
    pub stderr: Vec<u8>,
}

impl GhRunner for GhProcess {
    fn run<Word: AsRef<str>>(&self, call: &GhCall<'_, Word>) -> Result<GhOutput, CliError> {
        let input = call.input.map_or(&[][..], str::as_bytes);
        let done = ob_spawn::run(&mut self.command(call), input, call.limit, Group::Shared)
            .map_err(CliError::Spawn)?;
        if done.timed_out {
            return Err(timed_out(call));
        }
        let status = done.status;
        let (stdout, stderr) = (text(&done.stdout), text(&done.stderr));

        ob_meter::gh::ran(call.args, (!status.success()).then_some(stderr.as_str()));
        if status.success() {
            return Ok(GhOutput { stdout, stderr });
        }

        Err(failure(Box::new(GhExit {
            code: status.code(),
            stdout,
            stderr,
        })))
    }

    fn attached<Word: AsRef<str>>(&self, call: &GhCall<'_, Word>) -> Result<Option<i32>, CliError> {
        let mut child = self
            .command(call)
            .stdin(Stdio::null())
            .spawn()
            .map_err(CliError::Spawn)?;
        let status =
            ob_spawn::wait_within(&mut child, call.limit).ok_or_else(|| timed_out(call))?;

        ob_meter::gh::ran(call.args, None);

        Ok(status.code())
    }
}

/// A run past its limit is charged too: it may have reached GitHub.
fn timed_out<Word: AsRef<str>>(call: &GhCall<'_, Word>) -> CliError {
    ob_meter::gh::ran(call.args, None);
    CliError::TimedOut(call.limit)
}

/// The one place `gh`'s message text decides a failure's kind.
fn failure(exit: Box<GhExit>) -> CliError {
    if exit.stderr.starts_with("no pull requests found") {
        CliError::NoPullRequest(exit)
    } else {
        CliError::Failed(exit)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// `sh` stands in for `gh`.
    const SH: GhProcess = GhProcess { program: "sh" };

    fn kind(said: Result<GhOutput, CliError>) -> String {
        match said {
            Ok(out) => format!("ok {}", out.stdout),
            Err(CliError::Spawn(_)) => "spawn".to_owned(),
            Err(CliError::TimedOut(_)) => "timed out".to_owned(),
            Err(CliError::NoPullRequest(exit)) => format!("no pr {:?}", exit.code),
            Err(CliError::Failed(exit)) => {
                format!("failed {:?} {} {}", exit.code, exit.stdout, exit.stderr)
            }
        }
    }

    #[rstest]
    #[case::success("echo ' hi '", "ok hi")]
    #[case::no_pr(
        "echo 'no pull requests found for branch \"x\"' >&2; exit 1",
        "no pr Some(1)"
    )]
    #[case::failure_keeps_both_streams(
        "echo data; echo boom >&2; exit 2",
        "failed Some(2) data boom"
    )]
    #[case::too_slow("exec sleep 5", "timed out")]
    #[case::grandchild_holds_stdout("sleep 5 2>/dev/null & echo out", "timed out")]
    fn a_run_is_classified(#[case] script: &str, #[case] want: &str) {
        let limit = Duration::from_millis(if want == "timed out" { 50 } else { 10_000 });

        assert_eq!(kind(SH.run(&GhCall::new(&["-c", script], limit))), want);
    }

    #[test]
    fn input_reaches_stdin() {
        let call = GhCall::new(&["-c", "cat"], Duration::from_secs(10)).with_input(Some("body"));

        assert_eq!(kind(SH.run(&call)), "ok body");
    }

    #[test]
    fn a_missing_program_is_a_spawn_failure() {
        let missing = GhProcess {
            program: "/no/such/gh",
        };

        assert_eq!(
            kind(missing.run(&GhCall::new(&["x"], Duration::from_secs(1)))),
            "spawn"
        );
    }
}
