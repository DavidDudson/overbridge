//! Running `ps`, behind a trait so readers are tested with canned output and every call has a time limit.

use std::future::Future;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// What a `ps` run returned, as much of it as the readers use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsResult {
    /// The exit status; `None` when it timed out, was killed or did not start.
    pub status: Option<i32>,
    pub stdout: String,
}

impl PsResult {
    /// A run that did not finish: a timeout or a spawn failure.
    #[must_use]
    pub const fn failed() -> Self {
        Self {
            status: None,
            stdout: String::new(),
        }
    }
}

/// Runs `ps` with `args`.
pub trait PsRunner: Send + Sync {
    fn run(&self, args: &[&str]) -> impl Future<Output = PsResult> + Send;
}

/// The real `ps`, killed after `timeout`.
#[derive(Debug, Clone, Copy)]
pub struct SystemPs {
    pub timeout: Duration,
}

impl Default for SystemPs {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
        }
    }
}

impl PsRunner for SystemPs {
    async fn run(&self, args: &[&str]) -> PsResult {
        let mut cmd = Command::new("ps");
        cmd.args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match tokio::time::timeout(self.timeout, cmd.output()).await {
            Ok(Ok(out)) => PsResult {
                status: out.status.code(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            },
            _ => PsResult::failed(),
        }
    }
}
