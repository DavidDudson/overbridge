//! `overbridge perf`: the @perf Stats pane (a port of `src/perf-run.ts`). It reads `<meta>/perf.json`, which obd writes, and draws it
//! with the views of `ob-perf`. Views, switched with `v`: dashboard, sessions, commands, denials, usage, machine, errors, procs. The hooks, timeouts, findings, human and review views of `ob-perf` are not mounted yet: their rows are not in `perf.json`.

mod pane;
mod views;

use std::io;
use std::path::Path;

pub use pane::{Host, PerfPane};

/// The commands this crate answers.
pub const ROUTES: &[&[&str]] = &[&["perf"]];

/// How often the pane reads the world, in milliseconds (`PERF_REFRESH_MS` of the TypeScript pane).
pub const TICK_MS: i64 = 5_000;

/// What the pane says about a `POST /refresh/perf` reply: a failed rebuild names why, also on the 200 or 202 that
/// carries the last `error`.
///
/// # Errors
///
/// The notice to show when the reply is not a success or names an error.
pub fn refresh_outcome(status: u16, body: &str) -> Result<(), String> {
    let why = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|reply| reply.get("error")?.as_str().map(str::to_owned));

    match why {
        Some(why) => Err(format!("perf.json not rebuilt: {why}")),
        None if matches!(status, 200 | 202) => Ok(()),
        None => Err("perf.json could not be rebuilt. Showing the last views".to_owned()),
    }
}

/// Run the pane on the terminal until it quits.
///
/// # Errors
///
/// Fails when the terminal cannot be put in raw mode.
pub fn run(meta: &Path, host: &mut dyn Host) -> io::Result<()> {
    let mut pane = PerfPane::new(meta, host);

    ob_pane::run(&mut pane, TICK_MS)
}
