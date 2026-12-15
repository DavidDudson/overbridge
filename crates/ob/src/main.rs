//! `ob`: runs a ported command in Rust and hands every other command to the TypeScript CLI.

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::Command;

use anyhow::{Context, Result};
use ob::{KILL_SWITCH, PORTED, Route, TS_CLI_VAR, cli_mode, is_mcp, kill_switch, route, ts_cli};
use ob_cli::{Env, GitCli, Outcome};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let kill = kill_switch(std::env::var_os(KILL_SWITCH).as_ref());

    // `ob mcp` is the tool server, served here unless the kill switch sends it back to TypeScript.
    if !kill && is_mcp(&args) {
        return ob_mcp::run_child().map_err(anyhow::Error::msg);
    }

    // `ob guard-shadow` is the TypeScript guard's own call, after it has answered: it never reaches the TypeScript CLI
    if args.first().is_some_and(|a| a == "guard-shadow") {
        if !kill {
            guard_shadow(&args);
        }

        return Ok(());
    }

    if !kill && let Some(text) = native(&args) {
        return std::io::stdout()
            .write_all(text.as_bytes())
            .context("cannot write to stdout");
    }

    let program = ts_cli(std::env::var_os(TS_CLI_VAR));
    // exec replaces this process, so the shim adds one execve and nothing stays resident
    let err = Command::new(&program).args(&args).exec();

    Err(err).with_context(|| {
        format!(
            "cannot run the TypeScript CLI {}",
            program.to_string_lossy()
        )
    })
}

/// The Rust guard's shadow run over the payload on stdin. It has no one to tell: a failure is dropped, since the TypeScript guard has answered.
#[allow(
    clippy::let_underscore_must_use,
    reason = "the TypeScript guard has answered; a failed shadow run has no one to tell"
)]
fn guard_shadow(args: &[std::ffi::OsString]) {
    let words: Vec<String> = args
        .iter()
        .skip(1)
        .filter_map(|a| a.to_str().map(str::to_owned))
        .collect();
    let mut payload = String::new();

    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut payload).is_err() {
        return;
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());

    let _ = ob_guard::shadow::run(&words, &payload, &|k: &str| std::env::var(k).ok(), now);
}

/// What a ported command prints, when `rust.cli` is `on` and Rust can answer it; None runs the TypeScript CLI.
fn native(args: &[std::ffi::OsString]) -> Option<String> {
    let env = Env::from_process()?;

    if route(PORTED, cli_mode(&env.root), false, args) != Route::Rust {
        return None;
    }
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_str().map(str::to_owned))
        .collect::<Option<_>>()?;

    match ob_cli::run(&env, &GitCli, &words) {
        Outcome::Done(text) => Some(text),
        Outcome::Fallback => None,
    }
}
