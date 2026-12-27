//! The compact records the all-time views keep of a workspace.

use std::collections::HashSet;
use std::sync::Arc;

use crate::ordered::Ordered;
use crate::pressure::Span;
use crate::record::{Check, Denial, Reclaim, Record};
use crate::summary::{check_failed, check_gave_up};

/// One copy of each string held more than once.
#[derive(Debug, Default)]
pub(crate) struct Interner(HashSet<Arc<str>>);

impl Interner {
    /// The shared copy of `text`.
    pub(crate) fn intern(&mut self, text: &str) -> Arc<str> {
        if let Some(held) = self.0.get(text) {
            return Arc::clone(held);
        }
        let held: Arc<str> = Arc::from(text);
        self.0.insert(Arc::clone(&held));
        held
    }
}

/// One check run as the repo view reads it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CheckRun<'a> {
    pub(crate) at: f64,
    pub(crate) repo: &'a str,
    pub(crate) command: &'a str,
    pub(crate) full: Option<&'a str>,
    pub(crate) group: Option<&'a str>,
    pub(crate) cls: &'a str,
    pub(crate) run_ms: f64,
    pub(crate) queued_ms: f64,
    pub(crate) failed: bool,
    pub(crate) gave_up: bool,
}

impl<'a> CheckRun<'a> {
    pub(crate) fn of(check: &'a Check) -> Self {
        Self {
            at: check.at,
            repo: &check.repo,
            command: &check.command,
            full: check.full.as_deref(),
            group: check.group.as_deref(),
            cls: &check.cls,
            run_ms: check.run_ms,
            queued_ms: check.queued_ms,
            failed: check_failed(check),
            gave_up: check_gave_up(check),
        }
    }
}

/// A check run without what no all-time view reads.
#[derive(Debug)]
pub(crate) struct LeanCheck {
    at: f64,
    run_ms: f64,
    queued_ms: f64,
    repo: Arc<str>,
    command: Arc<str>,
    full: Option<Arc<str>>,
    group: Option<Arc<str>>,
    cls: Arc<str>,
    waits: Option<Box<Ordered<f64>>>,
    failed: bool,
    gave_up: bool,
}

impl LeanCheck {
    fn new(check: &Check, strings: &mut Interner) -> Self {
        Self {
            at: check.at,
            run_ms: check.run_ms,
            queued_ms: check.queued_ms,
            repo: strings.intern(&check.repo),
            command: strings.intern(&check.command),
            full: check.full.as_deref().map(|text| strings.intern(text)),
            group: check.group.as_deref().map(|text| strings.intern(text)),
            cls: strings.intern(&check.cls),
            waits: check.waits_ms.clone().map(Box::new),
            failed: check_failed(check),
            gave_up: check_gave_up(check),
        }
    }

    pub(crate) fn run(&self) -> CheckRun<'_> {
        CheckRun {
            at: self.at,
            repo: &self.repo,
            command: &self.command,
            full: self.full.as_deref(),
            group: self.group.as_deref(),
            cls: &self.cls,
            run_ms: self.run_ms,
            queued_ms: self.queued_ms,
            failed: self.failed,
            gave_up: self.gave_up,
        }
    }

    pub(crate) fn span(&self) -> Span<'_> {
        let run_start = self.at - self.run_ms;
        Span {
            start: run_start - self.queued_ms,
            run_start,
            end: self.at,
            waits: self.waits.as_deref(),
            head: None,
        }
    }
}

/// A workspace's checks, denials and reclaims, each in file order.
#[derive(Debug)]
pub(crate) struct Lean {
    pub(crate) checks: Vec<LeanCheck>,
    pub(crate) denials: Vec<Denial>,
    pub(crate) reclaims: Vec<Reclaim>,
}

impl Lean {
    pub(crate) fn new(records: &[&Record], strings: &mut Interner) -> Self {
        let mut checks: Vec<LeanCheck> = records
            .iter()
            .filter_map(|rec| {
                if let Record::Check(check) = rec {
                    Some(LeanCheck::new(check, strings))
                } else {
                    None
                }
            })
            .collect();
        let mut denials: Vec<Denial> = records
            .iter()
            .filter_map(|rec| {
                if let Record::Denial(denial) = rec {
                    Some(denial.clone())
                } else {
                    None
                }
            })
            .collect();
        let mut reclaims: Vec<Reclaim> = records
            .iter()
            .filter_map(|rec| {
                if let Record::Reclaim(reclaim) = rec {
                    Some(Reclaim::clone(reclaim))
                } else {
                    None
                }
            })
            .collect();
        checks.shrink_to_fit();
        denials.shrink_to_fit();
        reclaims.shrink_to_fit();
        Self {
            checks,
            denials,
            reclaims,
        }
    }
}
