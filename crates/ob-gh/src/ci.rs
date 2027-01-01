//! What a CI provider answers in: a run's failing step output, how it is shown, and the port that reads and reruns runs.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;

/// How long one `gh` read may run.
const GH_LIMIT: Duration = Duration::from_secs(60);

/// What one `gh` run printed.
#[derive(Debug)]
pub struct GhOut {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// `gh <args>` (in `dir`, when given) with both streams kept; one that cannot start or runs past the limit is a failure.
#[must_use]
pub fn gh_run(dir: Option<&Path>, args: &[&str]) -> GhOut {
    gh_run_within(dir, args, GH_LIMIT)
}

/// `gh_run` with its own limit, for a call that moves files.
#[must_use]
pub fn gh_run_within(dir: Option<&Path>, args: &[&str], limit: Duration) -> GhOut {
    let failed = |stderr: String| GhOut {
        ok: false,
        code: None,
        stdout: String::new(),
        stderr,
    };
    let mut command = Command::new("gh");

    command.args(args);
    if let Some(folder) = dir {
        command.current_dir(folder);
    }
    let done = match ob_spawn::run(&mut command, &[], limit, Group::Shared) {
        Ok(done) => done,
        Err(error) => return failed(error.to_string()),
    };
    let (stdout, stderr) = (
        String::from_utf8_lossy(&done.stdout).into_owned(),
        String::from_utf8_lossy(&done.stderr).into_owned(),
    );

    if done.timed_out {
        return failed("gh timed out".to_owned());
    }
    ob_meter::gh::ran(args, (!done.status.success()).then_some(stderr.as_str()));
    GhOut {
        ok: done.status.success(),
        code: done.status.code(),
        stdout,
        stderr,
    }
}
