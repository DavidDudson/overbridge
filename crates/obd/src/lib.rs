//! `obd`: the overbridge daemon. A Rust port of the TS server's single-instance, version-handshake and
//! `/status` rules (`src/server.ts`, `src/server-net.ts`, `src/version.ts`), run beside it as a sidecar.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

pub mod action_run;
mod agent_run;
mod batch_run;
mod button_run;
mod ci_run;
mod claims;
pub mod context_run;
pub mod daemon;
mod daemon_beats;
mod diff_notes;
pub mod diff_run;
mod diff_turn;
pub mod events;
mod export;
mod export_run;
mod export_status;
pub mod files;
pub mod gh_run;
pub mod gui_watch;
pub mod handler;
pub mod holder_run;
mod job_record;
mod keep_run;
mod landed;
pub mod local_run;
pub mod lsp_life;
pub mod lsp_route;
pub mod lsp_run;
mod machine_darwin;
pub mod mux_run;
pub mod pass;
mod perf_run;
mod perf_view;
pub mod pressure;
pub mod pressure_state;
pub mod priority;
pub mod priority_run;
mod prlist_files;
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
pub use spawn_run::rebuilder;
mod sweep_run;
pub mod ticker;
mod top_run;
pub mod upstream;
pub mod usage_pass;
pub mod usage_record;
pub mod version;
mod view_extra;
mod view_run;
mod wake_inbox;
mod wake_live;
mod wake_run;
mod watch_facts;
mod watch_host;
pub mod watch_nudge;
mod watch_route;
mod watch_run;
mod watch_stacks;
pub mod watch_tick;
pub mod webhook;
pub mod webhook_run;
mod worklist_run;

pub use watch_facts::open_proposals;
