//! The apps a repo declares in `overbridge.yml`, their records, and starting and stopping them (`src/apps.ts`).
//!
//! Everything that touches the machine goes through [`Host`], so the rules are tested with a fake.

mod host;
mod spec;
mod stop;

pub use host::{Host, Pace, Probe, Procs, Ready, Shell, System, with_port};
pub use spec::{
    Found, Record, Spec, Status, apps_dir, describe, label_of, log_path, read_record, record_path,
    spec_of, specs_of, status_of, stoppable_of, url_of, write_record,
};
pub use stop::{StopError, close_browsers, kill_group, kill_recorded, open_browser, stop_app};
