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

/// Run the pane on the terminal until it quits.
///
/// # Errors
///
/// Fails when the terminal cannot be put in raw mode.
pub fn run(meta: &Path, host: &mut dyn Host) -> io::Result<()> {
    let mut pane = PerfPane::new(meta, host);

    ob_pane::run(&mut pane, TICK_MS)
}
