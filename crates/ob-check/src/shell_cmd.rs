//! `ob shell`: run a command in a repo's dev shell (`shell` in `src/commands.ts`).
//!
//! The location, the repo's config and the dev-shell invocation are the ones `check` uses; the command then runs at once, with the
//! caller's stdin, stdout and stderr, and its exit code is ours. A command that cannot start, or a state or config this build cannot
//! read, fails with `overbridge: <message>` and exit 1: there is no TypeScript `shell` to hand it to.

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

/// `overbridge explore shell <repo>`: the user's shell in the explore checkout.
///
/// It runs inside the repo's dev shell when it has one. A config that does not load, or a dev shell that cannot start, leaves a plain shell and says so (`exploreShell` in the removed `src/explore-run.ts`).
pub fn run_explore_shell(env: &Env, repo: &str, log: &mut dyn FnMut(&str)) -> Exit {
    let dir = env.root.join("@explore").join(repo);
    let spec = match args::repo_config(env, &dir, repo) {
        Ok(config) => shell::Spec::from_config(&config),
        Err(Stop::Refuse(why)) => {
            log(&format!(
                "overbridge explore: {repo}'s config did not load ({why}); starting a shell without its dev shell"
            ));

            None
        }
        Err(Stop::Fallback) => {
            log(&format!(
                "overbridge explore: {repo}'s config was not read; starting a shell without its dev shell"
            ));

            None
        }
    };
    let program = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| "sh".to_owned());
    let plain = shell::Invocation {
        cmd: vec![program],
        cwd: dir.clone(),
        env: Vec::new(),
        stdout: None,
    };
    let invocation = match shell::invocation(
        repo,
        &dir,
        spec.as_ref(),
        plain.clone(),
        &shell::System {
            warn: warn_on_stderr,
        },
    ) {
        Ok(found) => found,
        Err(Stop::Refuse(message)) => return refused(log, &message),
        Err(Stop::Fallback) => plain,
    };
    let Some((first, rest)) = invocation.cmd.split_first() else {
        return Exit::Code(1);
    };
    let status = Command::new(first)
        .args(rest)
        .current_dir(&invocation.cwd)
        .envs(invocation.env.iter().map(|(name, value)| (name, value)))
        .status();

    Exit::Code(status.map_or(1, |done| done.code().unwrap_or(1)))
}

/// Run `overbridge shell <repo> [--ws name] [--dir path] -- <cmd>...`; `args` are the words after `shell`.
pub fn run_shell(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> i32 {
    match shell_exit(env, args, log) {
        Exit::Code(code) => code,
        Exit::Fallback => 1,
    }
}

const UNREADABLE: &str = "the workspace state or the repo's config could not be read";

fn shell_exit(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> Exit {
    let parsed = match args::parse_shell(args) {
        Parse::Run(parsed) => *parsed,
        Parse::Mode(_) => return refused(log, args::SHELL_USAGE),
        Parse::Refuse(message) => return refused(log, &message),
    };
    let target = args::locate(env, &parsed).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(Stop::Fallback) => return refused(log, UNREADABLE),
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
        Err(Stop::Fallback) => return refused(log, UNREADABLE),
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };
    let Some((program, rest)) = invocation.cmd.split_first() else {
        return refused(log, args::SHELL_USAGE);
    };
    let status = Command::new(program)
        .args(rest)
        .current_dir(&invocation.cwd)
        .envs(invocation.env.iter().map(|(name, value)| (name, value)))
        .status();

    match status {
        // TypeScript's `exitCode ?? 1`: a command killed by a signal has no code
        Ok(done) => Exit::Code(done.code().unwrap_or(1)),
        Err(error) => refused(log, &format!("cannot run {program}: {error}")),
    }
}
