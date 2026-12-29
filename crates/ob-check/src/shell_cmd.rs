//! `ob shell`: run a command in a repo's dev shell.
//!
//! The location, the repo's config and the dev-shell invocation are the ones `check` uses; the
//! command then runs at once, with the caller's stdin, stdout and stderr, and its exit code is
//! ours. A command that cannot start, or a state or config that cannot be read, fails with `overbridge: <message>` and exit 1.

use std::io::Write as _;
use std::process::Command;

use ob_cli::Env;

use crate::args::{self, Parse, Stop, Target, shell};
use crate::flow::Exit;

fn refused(log: &mut dyn FnMut(&str), message: &str) -> Exit {
    log(&format!("overbridge: {message}"));

    Exit::Code(1)
}

fn warn_on_stderr(message: &str) {
    // a closed stderr cannot be reported anywhere
    writeln!(std::io::stderr(), "{message}").unwrap_or_default();
}

/// Run `overbridge fmt <repo> [--ws name] [--dir path]`: the repo's `commands.format`, in its dev shell. `args` are the
/// words after `fmt`.
pub fn run_fmt(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> i32 {
    match fmt_exit(env, args, log) {
        Exit::Code(code) => code,
    }
}

fn fmt_exit(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> Exit {
    let parsed = match args::parse_fmt(args) {
        Parse::Run(parsed) => *parsed,
        Parse::Mode(_) => return refused(log, args::FMT_USAGE),
        Parse::Refuse(message) => return refused(log, &message),
    };
    let target = match args::locate(env, &parsed).and_then(|located| args::load(env, &located)) {
        Ok(found) => found,
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };
    let Some(script) = target
        .config
        .get("commands")
        .and_then(|commands| commands.get("format"))
        .and_then(|format| format.as_str())
    else {
        return refused(
            log,
            &format!("{} has no `commands.format` in overbridge.yml", target.repo),
        );
    };
    let command = ["sh", "-c", script].map(str::to_owned).to_vec();

    execute(&target, command, args::FMT_USAGE, log)
}

/// `overbridge explore shell <repo>`: the user's shell in the explore checkout.
///
/// It runs inside the repo's dev shell when it has one. A config that does not load, or a dev shell that cannot start, leaves a plain shell and says so.
pub fn run_explore_shell(env: &Env, repo: &str, log: &mut dyn FnMut(&str)) -> Exit {
    let dir = env.root.join("@explore").join(repo);
    let spec = match args::repo_config(env, &dir, repo) {
        Ok(config) => shell::Spec::from_config(&config),
        Err(Stop::Refuse(why)) => {
            log(&format!(
                "overbridge explore: {repo}'s config did not load ({why}). Starting a shell without its dev shell"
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
        plain,
        &shell::System {
            warn: warn_on_stderr,
        },
    ) {
        Ok(found) => found,
        Err(Stop::Refuse(message)) => return refused(log, &message),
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
    }
}

fn shell_exit(env: &Env, args: &[String], log: &mut dyn FnMut(&str)) -> Exit {
    let parsed = match args::parse_shell(args) {
        Parse::Run(parsed) => *parsed,
        Parse::Mode(_) => return refused(log, args::SHELL_USAGE),
        Parse::Refuse(message) => return refused(log, &message),
    };
    let target = args::locate(env, &parsed).and_then(|located| args::load(env, &located));
    let target = match target {
        Ok(found) => found,
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };

    execute(&target, parsed.command, args::SHELL_USAGE, log)
}

/// Run `command` in the target's dev shell; its exit code is ours.
fn execute(target: &Target, command: Vec<String>, usage: &str, log: &mut dyn FnMut(&str)) -> Exit {
    let invoked = shell::invocation(
        &target.repo,
        &target.dir,
        target.shell_spec().as_ref(),
        shell::Invocation {
            cmd: command,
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
        Err(Stop::Refuse(message)) => return refused(log, &message),
    };
    let Some((program, rest)) = invocation.cmd.split_first() else {
        return refused(log, usage);
    };
    let status = Command::new(program)
        .args(rest)
        .current_dir(&invocation.cwd)
        .envs(invocation.env.iter().map(|(name, value)| (name, value)))
        .status();

    match status {
        // a command killed by a signal has no code
        Ok(done) => Exit::Code(done.code().unwrap_or(1)),
        Err(error) => refused(log, &format!("cannot run {program}: {error}")),
    }
}
