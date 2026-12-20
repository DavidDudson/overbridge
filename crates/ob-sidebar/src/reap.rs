//! What the reaper (obd's keep tick) found, as the sidebar shows it (`readReapMarks` of `src/auto-remove.ts`).

use std::collections::{BTreeMap, BTreeSet};

/// What a host call failed with, one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(pub String);

/// What one reap found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reaped {
    /// The ended workspaces kept for unsaved work.
    pub unsaved: BTreeSet<String>,
    /// Workspace to the message of what failed; retried after the recheck time.
    pub faults: BTreeMap<String, String>,
}
