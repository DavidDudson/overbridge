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

/// The automation log in `meta`, held to the limits of the config of `root`.
pub(crate) fn automation_log(root: &std::path::Path, meta: &std::path::Path) -> ob_automation::Log {
    let text = ob_config::read_root_text(&root.join("config.yml"));

    ob_automation::automation_log(meta, text, |text| {
        ob_config::parse_yaml(text, "config.yml").ok()
    })
}
