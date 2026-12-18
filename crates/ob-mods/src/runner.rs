//! Running `git`, `claude` and `pnpm`: one trait, so the commands are tested without any of them.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// How long one command may run before it is killed (as the TypeScript `run` did).
const LIMIT: Duration = Duration::from_mins(15);

/// How a command went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    /// A run that did not start or did not pass.
    pub(crate) const fn failed(stderr: String) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            stderr,
        }
    }

    /// Stdout and stderr, each trimmed, the empty ones left out, joined by a newline: the text of an error message.
    pub(crate) fn combined(&self) -> String {
        [self.stdout.trim(), self.stderr.trim()]
            .iter()
            .filter(|text| !text.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Runs a command in a folder and reports how it went.
pub trait Runner {
    /// Run `cmd` (program first), in `cwd` when given; a program that cannot start is a failed run, not an error.
    fn run(&self, cmd: &[String], cwd: Option<&Path>) -> Run;
}

/// The real processes, each killed past a time limit.
#[derive(Debug, Clone, Copy)]
pub struct System;

impl Runner for System {
    fn run(&self, cmd: &[String], cwd: Option<&Path>) -> Run {
        let Some((program, args)) = cmd.split_first() else {
            return Run::failed("no command to run".to_owned());
        };
        let mut command = Command::new(program);

        command.args(args);
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }

        match ob_spawn::capture(&mut command, LIMIT) {
            Ok(got) => Run {
                ok: got.success,
                stdout: got.stdout,
                stderr: got.stderr,
            },
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => Run::failed(err.to_string()),
            Err(err) => Run::failed(format!("{program} could not be started: {err}")),
        }
    }
}
