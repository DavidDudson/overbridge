//! The apps a repo declares in `overbridge.yml`, their records, and starting and stopping them.
//!
//! The machine is reached only through [`Host`], so tests use a fake.

mod explore;
mod host;
mod spec;
mod stop;

pub use explore::{EXPLORE_TAB, explore_dir};
pub use host::{Host, Pace, Probe, Procs, Ready, Shell, System, with_port};
pub use spec::{
    Found, Record, Spec, Starter, Status, apps_dir, describe, label_of, log_path, read_record,
    record_path, spec_of, specs_of, status_of, stoppable_of, url_of, write_record,
};
pub use stop::{
    StopError, close_browsers, kill_group, kill_recorded, open_browser, runs_under, stop_app,
};
