//! The process boundary the work list reads and `native-tools coverage` share: a command in, what it printed out.

use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;

/// How long one `gh` or `jira` call may run.
const RUN_LIMIT: Duration = Duration::from_mins(15);

/// What a finished command printed, trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The process boundary: tests inject a fake.
pub trait Runner {
    fn run(&self, cmd: &[String]) -> Out;

    /// Whether `program` can be started at all.
    fn available(&self, _program: &str) -> bool {
        true
    }
}

/// Runs the command with the `PATH` of this process, every call time-limited.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandRunner;

impl Runner for CommandRunner {
    fn available(&self, program: &str) -> bool {
        ob_spawn::find_program(program, std::env::var_os("PATH").unwrap_or_default()).is_some()
    }

    fn run(&self, cmd: &[String]) -> Out {
        let failed = |why: String| Out {
            ok: false,
            stdout: String::new(),
            stderr: why,
        };
        let Some((program, args)) = cmd.split_first() else {
            return failed(String::new());
        };
        // `gh::spawned` below records the spawn itself
        ob_meter::count_child();
        if program == "gh" {
            ob_meter::count_gh();
        }
        let mut command = Command::new(program);
        command.args(args);
        let Ok(done) = ob_spawn::run(&mut command, &[], RUN_LIMIT, Group::Shared) else {
            return failed(format!("{program}: cannot run"));
        };
        if done.timed_out {
            return failed(format!(
                "{program} timed out after {}s",
                RUN_LIMIT.as_secs()
            ));
        }
        let (stdout, stderr) = (done.stdout, done.stderr);
        let code = done.status.code();

        let out = Out {
            ok: code == Some(0),
            stdout: String::from_utf8_lossy(&stdout).trim().to_owned(),
            stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
        };
        ob_meter::gh::spawned(program, args, out.ok, &out.stderr);
        out
    }
}
