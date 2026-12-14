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
