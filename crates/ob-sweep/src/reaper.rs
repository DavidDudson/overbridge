//! Auto-remove (`src/auto-remove.ts`): removes a workspace whose session the user closed on purpose once its git work is all pushed.

use std::collections::{BTreeMap, BTreeSet};

use crate::common::{PortError, is_orchestration_tab};

/// How long one sidebar trusts a git check of an ended workspace, or waits after a failure, before trying again.
pub const GIT_RECHECK_MS: u64 = 10_000;

/// What the reaper asks of the world, one workspace at a time. A failed answer is that workspace's fault; the others go on.
pub trait ReapPort {
    /// Whether the user ended the workspace's session on purpose.
    fn ended_for_good(&self, ws: &str) -> Result<bool, PortError>;
    /// Whether git holds no unsaved work.
    fn git_clean(&self, ws: &str) -> Result<bool, PortError>;
    /// Start removing `ws`; the refusal, or none once it is under way.
    fn remove(&self, ws: &str) -> Result<Option<String>, PortError>;
    /// Proposals still waiting on the user.
    fn open_proposals(&self, ws: &str) -> Result<u64, PortError>;
}

/// A sidebar entry the reaper looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReapCandidate {
    pub tab: String,
    /// A failed earlier removal; the workspace waits for the user instead of failing again every poll.
    pub error: Option<String>,
    /// The entry could not be read (bad cache or state record); the reaper leaves it alone.
    pub fault: Option<String>,
    /// An admin workspace: it ends only when the user removes it.
    pub admin: bool,
    /// A review environment or an iceboxed workspace: the reaper never ends those.
    pub parked: bool,
}

/// What one reap found: the ended workspaces kept for unsaved work, and those a check or removal failed on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReapResult {
    /// In the order they were found.
    pub unsaved: Vec<String>,
    /// Workspace to the message of what failed; retried after [`GIT_RECHECK_MS`].
    pub faults: BTreeMap<String, String>,
}

/// What the last look at an ended workspace found, trusted for [`GIT_RECHECK_MS`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Memo {
    Clean { at: u64, clean: bool },
    Fault { at: u64, message: String },
}

impl Memo {
    const fn at(&self) -> u64 {
        match self {
            Self::Clean { at, .. } | Self::Fault { at, .. } => *at,
        }
    }
}

/// The reaper's memory across polls of one sidebar.
#[derive(Debug, Clone, Default)]
pub struct Reaper {
    memos: BTreeMap<String, Memo>,
}

impl Reaper {
    pub fn new() -> Self {
        Self::default()
    }

    fn fresh(memo: &Memo, now: u64) -> bool {
        now.saturating_sub(memo.at()) < GIT_RECHECK_MS
    }

    fn is_clean(&mut self, ws: &str, now: u64, port: &impl ReapPort) -> Result<bool, PortError> {
        if let Some(Memo::Clean { clean, .. }) = self.memos.get(ws).filter(|m| Self::fresh(m, now))
        {
            return Ok(*clean);
        }
        let clean = port.git_clean(ws)?;
        self.memos
            .insert(ws.to_owned(), Memo::Clean { at: now, clean });
        Ok(clean)
    }

    /// Looks at one candidate: true when it is a workspace the reaper dealt with, so its memo is kept; the unsaved list grows.
    fn look(
        &mut self,
        ws: &str,
        now: u64,
        port: &impl ReapPort,
        unsaved: &mut Vec<String>,
    ) -> Result<bool, PortError> {
        if !port.ended_for_good(ws)? || port.open_proposals(ws)? > 0 {
            return Ok(false);
        }
        if !self.is_clean(ws, now, port)? {
            unsaved.push(ws.to_owned());
            return Ok(true);
        }
        port.remove(ws)?;
        Ok(true)
    }

    /// Removes every candidate whose session the user closed on purpose and whose git work is all pushed, one at a time: a failure
    /// (gone from state since the list was built, a locked state file) is reported for that workspace alone.
    pub fn reap(
        &mut self,
        candidates: &[ReapCandidate],
        now: u64,
        port: &impl ReapPort,
    ) -> ReapResult {
        let mut unsaved = Vec::new();
        let mut faults = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for c in candidates {
            if is_orchestration_tab(&c.tab)
                || c.admin
                || c.parked
                || c.error.is_some()
                || c.fault.is_some()
            {
                continue;
            }
            if let Some(Memo::Fault { message, .. }) =
                self.memos.get(&c.tab).filter(|m| Self::fresh(m, now))
            {
                seen.insert(c.tab.clone());
                faults.insert(c.tab.clone(), message.clone());
                continue;
            }
            match self.look(&c.tab, now, port, &mut unsaved) {
                Ok(true) => {
                    seen.insert(c.tab.clone());
                }
                Ok(false) => {}
                Err(e) => {
                    let message = e.to_string();
                    seen.insert(c.tab.clone());
                    self.memos.insert(
                        c.tab.clone(),
                        Memo::Fault {
                            at: now,
                            message: message.clone(),
                        },
                    );
                    faults.insert(c.tab.clone(), message);
                }
            }
        }
        self.memos.retain(|ws, _| seen.contains(ws));
        ReapResult { unsaved, faults }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// Answers fixed per workspace, recording git checks and removals; `broken` names what throws for a workspace.
    #[derive(Default)]
    struct Fake {
        ended: BTreeSet<&'static str>,
        dirty: RefCell<BTreeSet<&'static str>>,
        proposals: BTreeMap<&'static str, u64>,
        broken: RefCell<BTreeMap<&'static str, &'static str>>,
        git_checks: RefCell<Vec<String>>,
        removed: RefCell<Vec<String>>,
    }

    impl Fake {
        fn ended(names: &[&'static str]) -> Self {
            Self {
                ended: names.iter().copied().collect(),
                ..Self::default()
            }
        }

        fn breaks(&self, what: &'static str, ws: &str) -> Result<(), PortError> {
            match self
                .broken
                .borrow()
                .iter()
                .find(|(w, k)| **w == ws && **k == what)
            {
                Some(_) => Err(PortError::new(format!("{what} failed for {ws}"))),
                None => Ok(()),
            }
        }
    }

    impl ReapPort for Fake {
        fn ended_for_good(&self, ws: &str) -> Result<bool, PortError> {
            self.breaks("ended", ws)?;
            Ok(self.ended.contains(ws))
        }
        fn git_clean(&self, ws: &str) -> Result<bool, PortError> {
            self.git_checks.borrow_mut().push(ws.to_owned());
            self.breaks("git", ws)?;
            Ok(!self.dirty.borrow().contains(ws))
        }
        fn remove(&self, ws: &str) -> Result<Option<String>, PortError> {
            self.breaks("remove", ws)?;
            self.removed.borrow_mut().push(ws.to_owned());
            Ok(None)
        }
        fn open_proposals(&self, ws: &str) -> Result<u64, PortError> {
            Ok(self.proposals.get(ws).copied().unwrap_or(0))
        }
    }

    fn tab(name: &str) -> ReapCandidate {
        ReapCandidate {
            tab: name.into(),
            ..ReapCandidate::default()
        }
    }

    fn names(list: &RefCell<Vec<String>>) -> Vec<String> {
        list.borrow().clone()
    }

    #[test]
    fn a_workspace_with_proposals_waiting_is_kept() {
        let mut f = Fake::ended(&["a", "b"]);
        f.proposals.insert("a", 1);
        let r = Reaper::new().reap(&[tab("a"), tab("b")], 1_000_000, &f);
        assert_eq!(names(&f.removed), vec!["b"]);
        assert_eq!(r.unsaved, Vec::<String>::new());
    }

    #[test]
    fn clean_ended_workspaces_go_and_dirty_ones_are_unsaved() {
        let f = Fake::ended(&["a", "b"]);
        f.dirty.borrow_mut().insert("b");
        let r = Reaper::new().reap(&[tab("a"), tab("b"), tab("c")], 1_000_000, &f);
        assert_eq!(names(&f.removed), vec!["a"]);
        assert_eq!(r.unsaved, vec!["b"]);
        assert_eq!(names(&f.git_checks), vec!["a", "b"]);
    }

    #[test]
    fn nothing_that_must_stay_is_touched() {
        let f = Fake::ended(&["@root", "a", "adm", "frozen", "b"]);
        let candidates = [
            tab("@root"),
            ReapCandidate {
                error: Some("pre-remove hook failed".into()),
                ..tab("a")
            },
            ReapCandidate {
                admin: true,
                ..tab("adm")
            },
            ReapCandidate {
                parked: true,
                ..tab("frozen")
            },
            ReapCandidate {
                fault: Some("top cache: got null".into()),
                ..tab("b")
            },
        ];
        let r = Reaper::new().reap(&candidates, 1_000_000, &f);
        assert_eq!(names(&f.removed), Vec::<String>::new());
        assert_eq!(names(&f.git_checks), Vec::<String>::new());
        assert_eq!(r, ReapResult::default());
    }

    #[test]
    fn git_is_checked_once_per_window_then_removed_once_pushed() {
        let f = Fake::ended(&["b"]);
        f.dirty.borrow_mut().insert("b");
        let mut reaper = Reaper::new();
        reaper.reap(&[tab("b")], 1_000_000, &f);
        f.dirty.borrow_mut().clear();
        assert_eq!(reaper.reap(&[tab("b")], 1_000_000, &f).unsaved, vec!["b"]);
        assert_eq!(names(&f.git_checks), vec!["b"]);
        assert_eq!(
            reaper
                .reap(&[tab("b")], 1_000_000 + GIT_RECHECK_MS - 1, &f)
                .unsaved,
            vec!["b"]
        );
        assert_eq!(
            reaper
                .reap(&[tab("b")], 1_000_000 + GIT_RECHECK_MS, &f)
                .unsaved,
            Vec::<String>::new()
        );
        assert_eq!(names(&f.removed), vec!["b"]);
    }

    #[test]
    fn one_workspaces_failure_marks_it_alone() {
        for (what, ws) in [("git", "a"), ("ended", "a"), ("remove", "a")] {
            let f = Fake::ended(&["a", "b"]);
            f.broken.borrow_mut().insert(ws, what);
            let r = Reaper::new().reap(&[tab("a"), tab("b")], 1_000_000, &f);
            assert_eq!(
                r.faults.get("a").map(String::as_str),
                Some(format!("{what} failed for a").as_str()),
                "{what}"
            );
            assert_eq!(r.faults.len(), 1, "{what}");
            assert_eq!(names(&f.removed), vec!["b"], "{what}");
        }
    }

    #[test]
    fn a_fault_is_held_for_the_window_then_retried() {
        let f = Fake::ended(&["a"]);
        f.broken.borrow_mut().insert("a", "remove");
        let mut reaper = Reaper::new();
        assert_eq!(reaper.reap(&[tab("a")], 1_000_000, &f).faults.len(), 1);
        f.broken.borrow_mut().clear();
        assert_eq!(reaper.reap(&[tab("a")], 1_000_001, &f).faults.len(), 1);
        assert_eq!(names(&f.removed), Vec::<String>::new());
        assert_eq!(
            reaper
                .reap(&[tab("a")], 1_000_000 + GIT_RECHECK_MS, &f)
                .faults
                .len(),
            0
        );
        assert_eq!(names(&f.removed), vec!["a"]);
    }

    #[test]
    fn a_fault_is_forgotten_once_the_workspace_leaves_the_list() {
        let f = Fake::ended(&["a"]);
        f.broken.borrow_mut().insert("a", "remove");
        let mut reaper = Reaper::new();
        reaper.reap(&[tab("a")], 1_000_000, &f);
        assert_eq!(reaper.reap(&[], 1_000_001, &f).faults.len(), 0);
        f.broken.borrow_mut().clear();
        assert_eq!(reaper.reap(&[tab("a")], 1_000_002, &f).faults.len(), 0);
        assert_eq!(names(&f.removed), vec!["a"]);
    }
}
