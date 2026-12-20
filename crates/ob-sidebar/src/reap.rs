//! The session-end reaper (`createReaper` of `src/auto-remove.ts`): removes the workspaces whose session the user closed on purpose and
//! whose git work is all pushed, one at a time, so a throw is reported for that workspace alone.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How long one sidebar trusts a git check of an ended workspace, or waits after a failure, before trying again.
const GIT_RECHECK_MS: f64 = 10_000.0;

/// What a host call failed with, one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError(pub String);

/// What the reaper asks of the world. Each call may fail for one workspace without costing the others.
pub trait ReapHost {
    /// Whether the user closed the workspace's session on purpose.
    ///
    /// # Errors
    /// When the session record cannot be read.
    fn ended_for_good(&self, ws: &str) -> Result<bool, HostError>;
    /// Whether all the workspace's git work is pushed.
    ///
    /// # Errors
    /// When git cannot read the workspace.
    fn git_clean(&self, ws: &str) -> Result<bool, HostError>;
    /// How many change proposals still wait on the workspace.
    ///
    /// # Errors
    /// When the proposal store cannot be read.
    fn open_proposals(&self, ws: &str) -> Result<u32, HostError>;
    /// Starts removing the workspace.
    ///
    /// # Errors
    /// When the removal cannot start.
    fn remove(&self, ws: &str) -> Result<(), HostError>;
}

/// A sidebar entry the reaper looks at.
#[derive(Debug, Clone, Default)]
pub struct ReapCandidate {
    pub tab: String,
    /// A failed earlier removal; the workspace waits for the user instead of failing again every poll.
    pub error: Option<String>,
    /// The entry could not be read; the reaper leaves it alone.
    pub fault: Option<String>,
    /// An admin workspace: it ends only when the user removes it.
    pub admin: bool,
    /// An orchestration tab, which never ends.
    pub orchestration: bool,
}

/// What one reap found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reaped {
    /// The ended workspaces kept for unsaved work.
    pub unsaved: BTreeSet<String>,
    /// Workspace to the message of what failed; retried after the recheck time.
    pub faults: BTreeMap<String, String>,
}

/// What the last look at an ended workspace found, trusted for the recheck time.
#[derive(Debug, Clone, PartialEq)]
enum Memo {
    Git { at_ms: f64, clean: bool },
    Fault { at_ms: f64, fault: String },
}

enum Verdict {
    Skip,
    Unsaved,
    Removed,
}

/// The reaper's memory between polls.
#[derive(Debug, Default)]
pub struct Reaper {
    memos: HashMap<String, Memo>,
}

impl Reaper {
    fn is_clean(&mut self, host: &impl ReapHost, ws: &str, now: f64) -> Result<bool, HostError> {
        if let Some(Memo::Git { at_ms, clean }) = self.memos.get(ws)
            && now - at_ms < GIT_RECHECK_MS
        {
            return Ok(*clean);
        }

        let clean = host.git_clean(ws)?;

        self.memos
            .insert(ws.to_owned(), Memo::Git { at_ms: now, clean });

        Ok(clean)
    }

    fn inspect(&mut self, host: &impl ReapHost, ws: &str, now: f64) -> Result<Verdict, HostError> {
        if !host.ended_for_good(ws)? || host.open_proposals(ws)? > 0 {
            return Ok(Verdict::Skip);
        }

        if !self.is_clean(host, ws, now)? {
            return Ok(Verdict::Unsaved);
        }

        host.remove(ws)?;

        Ok(Verdict::Removed)
    }

    /// Reaps `candidates` at `now`.
    pub fn reap(&mut self, host: &impl ReapHost, candidates: &[ReapCandidate], now: f64) -> Reaped {
        let mut reaped = Reaped::default();
        let mut seen: Vec<&str> = Vec::new();

        for candidate in candidates {
            let ws = candidate.tab.as_str();

            if candidate.orchestration
                || candidate.admin
                || candidate.error.is_some()
                || candidate.fault.is_some()
            {
                continue;
            }

            if let Some(Memo::Fault { at_ms, fault }) = self.memos.get(ws)
                && now - at_ms < GIT_RECHECK_MS
            {
                seen.push(ws);
                reaped.faults.insert(ws.to_owned(), fault.clone());
                continue;
            }

            match self.inspect(host, ws, now) {
                Ok(Verdict::Skip) => {}
                Ok(Verdict::Unsaved) => {
                    seen.push(ws);
                    reaped.unsaved.insert(ws.to_owned());
                }
                Ok(Verdict::Removed) => seen.push(ws),
                Err(HostError(fault)) => {
                    seen.push(ws);
                    self.memos.insert(
                        ws.to_owned(),
                        Memo::Fault {
                            at_ms: now,
                            fault: fault.clone(),
                        },
                    );
                    reaped.faults.insert(ws.to_owned(), fault);
                }
            }
        }

        self.memos.retain(|ws, _| seen.contains(&ws.as_str()));
        reaped
    }
}
