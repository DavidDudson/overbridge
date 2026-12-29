use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// `None` when it timed out, was killed or did not start.
    pub status: Option<i32>,
    pub stdout: String,
}

impl Output {
    #[must_use]
    pub const fn failed() -> Self {
        Self {
            status: None,
            stdout: String::new(),
        }
    }
}

pub trait Runner: Send + Sync {
    fn run(&self, args: &[&str]) -> impl Future<Output = Output> + Send;
}

#[derive(Debug, Clone, Copy)]
pub struct System {
    pub timeout: Duration,
}

impl Default for System {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
        }
    }
}

impl Runner for System {
    async fn run(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new("ps");
        // a comma decimal point drops every line with a `%cpu`; `LC_ALL` would override `LC_NUMERIC`
        cmd.args(args)
            .env_remove("LC_ALL")
            .env("LC_NUMERIC", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match tokio::time::timeout(self.timeout, cmd.output()).await {
            Ok(Ok(out)) => Output {
                status: out.status.code(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            },
            _ => Output::failed(),
        }
    }
}
