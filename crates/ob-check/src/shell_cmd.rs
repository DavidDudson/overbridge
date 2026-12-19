//! `ob shell`: run a command in a repo's dev shell (`shell` in `src/commands.ts`).
//!
//! The location, the repo's config and the dev-shell invocation are the ones `check` uses; the command then runs at once, with the
//! caller's stdin, stdout and stderr, and its exit code is ours. A command that cannot start is TypeScript's, since nothing ran.

use std::io::Write as _;
use std::process::Command;

use ob_cli::Env;

use crate::args::{self, Parse, Stop, shell};
use crate::flow::Exit;

fn refused(log: &mut dyn FnMut(&str), message: &str) -> Exit {
    log(&format!("overbridge: {message}"));

    Exit::Code(1)
}

fn warn_on_stderr(message: &str) {
    // a closed stderr cannot be reported anywhere
    writeln!(std::io::stderr(), "{message}").unwrap_or_default();
}

/// Run `overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...`; `args` are the words after `shell`.
pub fn run_shell(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> Exit {
    let parsed = match args::parse_shell(args) {
        Parse::Run(parsed) => *parsed,
        Parse::Fallback | Parse::Mode(_) => return Exit::Fallback,
        Parse::Refuse(message) => return refused(log, &message),
    };
    let target = args::locate(env, &parsed).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(Stop::Fallback) => return Exit::Fallback,
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };
    let invoked = shell::invocation(
        &target.repo,
        &target.dir,
        target.shell_spec().as_ref(),
        shell::Invocation {
            cmd: parsed.command,
            cwd: target.cwd.clone(),
            env: Vec::new(),
            stdout: None,
        },
        &shell::System {
            warn: warn_on_stderr,
        },
    );
    let invocation = match invoked {
        Ok(found) => found,
        Err(Stop::Fallback) => return Exit::Fallback,
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };
    let Some((program, rest)) = invocation.cmd.split_first() else {
        return Exit::Fallback;
    };
    let status = Command::new(program)
        .args(rest)
        .current_dir(&invocation.cwd)
        .envs(invocation.env.iter().map(|(name, value)| (name, value)))
        .status();

    // TypeScript's `exitCode ?? 1`: a command killed by a signal has no code
    status.map_or(Exit::Fallback, |done| Exit::Code(done.code().unwrap_or(1)))
}
