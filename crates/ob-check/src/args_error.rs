//! The typed failures of `args` and its `shell` module.

/// The `usage` text of `src/main.ts`, appended to most refusals.
pub const USAGE: &str = "usage: overbridge check [repo] [--ws name] [--dir path] [--timeout-seconds n] [--force] [--fresh] [--quiet] [--tail n] [--grep re] -- <cmd>...\n       overbridge check [repo] --graph-build <target> [-p a,b] [--only] [--affected [--base ref]]\n       overbridge check [repo] --changed [--base ref] [--targets lint,typecheck,test]\n       overbridge check [repo] --assertions [--base ref]\n       overbridge check [repo] --pre-commit [--base ref] [--force]";

/// A `--grep` source that is not a regular expression.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("--grep expects a regular expression (got '{text}')\n{USAGE}")]
pub struct GrepError {
    /// The text the user gave.
    pub text: String,
}

/// The spec's `env` command could not run or exited unsuccessfully.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("shell.env `{command}` failed in {dir}:\n{reason}")]
pub struct CaptureError {
    /// The command that failed.
    pub command: Box<str>,
    /// Where it ran.
    pub dir: Box<str>,
    /// The spawn error, or what the command wrote to stderr.
    pub reason: Box<str>,
}

impl CaptureError {
    pub(crate) fn new(command: &str, dir: &std::path::Path, reason: &str) -> Self {
        Self {
            command: command.into(),
            dir: dir.display().to_string().into(),
            reason: reason.into(),
        }
    }
}
