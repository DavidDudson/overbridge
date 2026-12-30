use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// A longer command is killed.
const LIMIT: Duration = Duration::from_mins(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    pub(crate) const fn failed(stderr: String) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            stderr,
        }
    }

    /// Stdout and stderr trimmed, empty ones dropped, joined by a newline.
    pub(crate) fn combined(&self) -> String {
        [self.stdout.trim(), self.stderr.trim()]
            .iter()
            .filter(|text| !text.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub trait Runner {
    /// `cmd` is the program first. A program that cannot start is a failed run, not an error.
    fn run(&self, cmd: &[String], cwd: Option<&Path>) -> Run;
}

#[derive(Debug, Clone, Copy)]
pub struct System;

impl Runner for System {
    // arch-allow(git-spawn): the mods runner also runs git: time-limited by LIMIT, not counted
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
