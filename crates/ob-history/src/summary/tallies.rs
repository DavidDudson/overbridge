//! The tallies a summary keeps for tools, checks and commands.

use super::{Check, Keyed, Value, num, obj};

/// `Tally`: how often and how long.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tally {
    /// Calls.
    pub count: f64,
    /// Time in them.
    pub ms: f64,
}

impl Tally {
    pub(super) fn bump(&mut self, ms: f64) {
        self.count += 1.0;
        self.ms += ms;
    }

    pub(super) fn to_json(self) -> Value {
        obj([("count", num(self.count)), ("ms", num(self.ms))])
    }
}

/// Check runs of one class.
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Time waiting in the check queue.
    pub queued_ms: f64,
}

impl CheckTally {
    pub(super) fn to_json(self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("failed", num(self.failed)),
            ("queuedMs", num(self.queued_ms)),
        ])
    }
}

/// `GroupTally`: check runs of one group.
#[derive(Debug, Clone, Default)]
pub struct GroupTally {
    /// Runs and their time.
    pub tally: Tally,
    /// Runs that ended non-zero on their own.
    pub failed: f64,
    /// Time waiting in the check queue.
    pub queued_ms: f64,
    /// The class of the latest run.
    pub cls: String,
    /// The slowest single run.
    pub max_ms: f64,
    /// The distinct full command lines, newest first, at most three.
    pub fulls: Vec<String>,
}

impl GroupTally {
    /// As `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("failed", num(self.failed)),
            ("queuedMs", num(self.queued_ms)),
            ("cls", Value::String(self.cls.clone())),
            ("maxMs", num(self.max_ms)),
            (
                "fulls",
                Value::Array(self.fulls.iter().cloned().map(Value::String).collect()),
            ),
        ])
    }
}

/// `checkFailed`: a run that ended non-zero on its own; a killed run is not the command's failure.
#[must_use]
pub fn check_failed(rec: &Check) -> bool {
    rec.exit != 0.0 && rec.killed != Some(true)
}

/// `addCheck`: add a check run to `groups`.
pub fn add_check(groups: &mut Keyed<GroupTally>, rec: &Check) {
    let key = rec.group.as_deref().unwrap_or(&rec.command);
    let full = rec.full.as_deref().unwrap_or(&rec.command);
    let grp = groups.entry(key, GroupTally::default);
    grp.tally.count += 1.0;
    grp.tally.ms += rec.run_ms;
    grp.failed += f64::from(u8::from(check_failed(rec)));
    grp.queued_ms += rec.queued_ms;
    grp.cls.clone_from(&rec.cls);
    grp.max_ms = grp.max_ms.max(rec.run_ms);
    grp.fulls.retain(|file| file != full);
    grp.fulls.insert(0, full.to_owned());
    grp.fulls.truncate(3);
}

/// Claude Bash calls of one command label.
#[derive(Debug, Clone, Default)]
pub struct CommandTally {
    /// Calls and their time.
    pub tally: Tally,
    /// Context the calls added, summed over the `ctx_n` calls that were measured.
    pub ctx: f64,
    /// Calls whose context growth was measured.
    pub ctx_n: f64,
    /// The command class.
    pub cls: String,
    /// Calls that failed.
    pub failed: f64,
    /// The slowest single call.
    pub max_ms: f64,
}

impl CommandTally {
    /// As `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        obj([
            ("count", num(self.tally.count)),
            ("ms", num(self.tally.ms)),
            ("cls", Value::String(self.cls.clone())),
            ("failed", num(self.failed)),
            ("maxMs", num(self.max_ms)),
            ("ctx", num(self.ctx)),
            ("ctxN", num(self.ctx_n)),
        ])
    }
}
