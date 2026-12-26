//! `overbridge perf`: the @perf Stats pane.
//!
//! It reads `<meta>/perf.json`, which obd writes, and draws it with the views of `ob-perf`. Views, switched
//! with `v`: dashboard, sessions, commands, denials, usage, machine, errors, procs, then the check queue, check runs and the
//! Bash, REPL and tool calls, which `ob-checks` reads from the queue and history. The hooks, timeouts, findings, human and
//! review views of `ob-perf` are not mounted: their rows are not in `perf.json`.

mod local;
mod pane;
mod views;

use std::io;

pub use local::Local;
pub use pane::{Host, PerfPane};

pub const ROUTES: &[&[&str]] = &[&["perf"]];

pub const TICK_MS: i64 = 5_000;

/// Reads a `POST /refresh/perf` reply.
///
/// A failed rebuild can also come on a 200 or 202 that carries the last `error`.
///
/// # Errors
///
/// The notice when the reply is not a success or names an error.
pub fn refresh_outcome(status: u16, body: &str) -> Result<(), String> {
    let why = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|reply| reply.get("error")?.as_str().map(str::to_owned));

    match why {
        Some(why) => Err(format!("perf views not rebuilt: {why}")),
        None if matches!(status, 200 | 202) => Ok(()),
        None => Err("perf views could not be rebuilt. Showing the last views".to_owned()),
    }
}

/// # Errors
///
/// The terminal cannot be put in raw mode.
pub fn run(host: &mut dyn Host) -> io::Result<()> {
    let mut pane = PerfPane::new(host);

    ob_pane::run(&mut pane, TICK_MS)
}
