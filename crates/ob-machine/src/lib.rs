//! The machine passes and the reaper. `obd` schedules them and `obd-cmd` runs one on request.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see the note in
// `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod gpu;
pub mod pass;
pub mod pressure;
pub mod pressure_state;
pub mod priority;
pub mod priority_run;
pub mod reap;
pub mod reap_run;
pub mod reclaim;
pub mod reclaim_pass;
pub mod reclaim_run;
pub mod spawns_record;
pub mod tops;
pub mod usage_pass;
pub mod usage_record;
