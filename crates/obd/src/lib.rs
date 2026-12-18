//! `obd`: the overbridge daemon. A Rust port of the TS server's single-instance, version-handshake and
//! `/status` rules (`src/server.ts`, `src/server-net.ts`, `src/version.ts`), run beside it as a sidecar.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

pub mod batch_run;
pub mod ci_run;
pub mod claims;
pub mod context_run;
pub mod daemon;
mod daemon_beats;
pub mod events;
pub mod export;
pub mod export_run;
pub mod export_status;
pub mod files;
pub mod gh_run;
pub mod gui_watch;
pub mod handler;
pub mod job_record;
pub mod mux_run;
pub mod pass;
pub mod perf_run;
pub mod pressure;
pub mod pressure_state;
pub mod priority;
pub mod priority_run;
pub mod prlist_files;
pub mod prlist_run;
pub mod reap;
pub mod reap_run;
pub mod reclaim;
pub mod reclaim_pass;
pub mod reclaim_run;
pub mod session_route;
pub mod session_run;
pub mod silence_run;
mod spawn_run;
pub mod sweep_run;
pub mod ticker;
pub mod top_run;
pub mod upstream;
pub mod usage_pass;
pub mod usage_record;
pub mod version;
mod view_extra;
pub mod view_run;
pub mod watch_facts;
pub mod watch_host;
pub mod watch_nudge;
pub mod watch_route;
pub mod watch_run;
pub mod watch_stacks;
pub mod watch_tick;
pub mod webhook;
pub mod webhook_run;
pub mod worklist_run;
