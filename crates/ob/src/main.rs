//! `ob`: runs a ported command in Rust and hands every other command to the TypeScript CLI.

use std::os::unix::process::CommandExt;
use std::process::Command;

use anyhow::{Context, Result};
use ob::{KILL_SWITCH, Mode, PORTED, Route, TS_CLI_VAR, is_mcp, kill_switch, route, ts_cli};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let kill = kill_switch(std::env::var_os(KILL_SWITCH).as_ref());

    // `ob mcp` is the tool server, served here unless the kill switch sends it back to TypeScript.
    if !kill && is_mcp(&args) {
        return ob_mcp::run_child().map_err(anyhow::Error::msg);
    }

    // The `rust.cli` config mode is not read yet: with no ported command, every route is TypeScript.
    match route(PORTED, Mode::Off, kill, &args) {
        Route::TypeScript | Route::Rust => {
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
    }
}
