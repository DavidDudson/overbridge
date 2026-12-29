//! `shot gui`: the repo's own capture script, carried in the binary so `just gui-shot` and this command cannot drift.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;

const SCRIPT: &str = include_str!("../../../../.github/scripts/gui-shot.sh");
const LIMIT: Duration = Duration::from_secs(120);

pub(super) struct Shot<'a> {
    pub(super) scenario: &'a str,
    pub(super) out: &'a Path,
    pub(super) size: &'a str,
    pub(super) bin: &'a Path,
}

/// Runs the capture; a test records it instead.
pub(super) trait Host {
    fn capture(&self, shot: &Shot<'_>) -> Result<(), String>;
}

pub(super) struct System;

impl Host for System {
    fn capture(&self, shot: &Shot<'_>) -> Result<(), String> {
        let mut command = Command::new("bash");
        command
            .args(["-c", SCRIPT, "gui-shot", shot.scenario])
            .arg(shot.out)
            .arg(shot.size)
            .arg(shot.bin);
        // its own group, so a late run leaves no compositor or window behind
        let done = ob_spawn::run(&mut command, &[], LIMIT, Group::Own)
            .map_err(|why| format!("bash could not run: {why}"))?;

        if done.timed_out {
            return Err(format!("the capture ran over {}s", LIMIT.as_secs()));
        }
        if done.status.success() {
            return Ok(());
        }

        Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
    }
}
