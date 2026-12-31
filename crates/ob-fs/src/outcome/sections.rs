//! The review, proposal and pull request sections.

use serde::{Deserialize, Serialize};

use super::{MAX_ITEMS, clipped};

/// The local review of a branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Review {
    pub personas: Vec<String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Disposition {
    Open,
    Fixed,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub severity: String,
    pub disposition: Disposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// `file:line`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// When it was fixed or dismissed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// Who decided that: `you` or `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// When and by whom a finding was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decided {
    pub at: u64,
    pub by: Decider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decider {
    You,
    Agent,
}

impl Decider {
    const fn word(self) -> &'static str {
        match self {
            Self::You => "you",
            Self::Agent => "agent",
        }
    }
}

/// One change put to the user for approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: u64,
    pub kind: String,
    pub file: String,
    pub why: String,
    /// `pending`, `approved`, `denied`, `changed`, `edited` or `withdrawn`.
    pub decision: String,
    /// When it was first recorded with this decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Checks {
    pub passed: u64,
    pub pending: u64,
    pub failing: Vec<String>,
}

/// The branch's pull request, as last read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u64,
    pub url: Option<String>,
    /// `merged`, `closed` or how the open PR stands; absent when only its number is known.
    pub state: Option<String>,
    /// GitHub's review decision.
    pub review: Option<String>,
    pub checks: Option<Checks>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Who merged it, else who closed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additions: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deletions: Option<u64>,
}

impl Review {
    /// Add a panel's reviewers and findings. A finding already held keeps what became of it.
    pub fn add(
        &mut self,
        personas: impl IntoIterator<Item = String>,
        findings: impl IntoIterator<Item = Finding>,
    ) {
        for persona in personas {
            if !self.personas.contains(&persona) && self.personas.len() < MAX_ITEMS {
                self.personas.push(persona);
            }
        }
        for next in findings {
            if !self.findings.iter().any(|finding| finding.id == next.id)
                && self.findings.len() < MAX_ITEMS
            {
                self.findings.push(Finding {
                    summary: next.summary.as_deref().map(clipped),
                    ..next
                });
            }
        }
    }

    /// Say what became of finding `id`, when this review holds it.
    pub fn dispose(
        &mut self,
        id: &str,
        disposition: Disposition,
        reason: Option<&str>,
        decided: Decided,
    ) {
        for finding in self.findings.iter_mut().filter(|finding| finding.id == id) {
            finding.disposition = disposition;
            finding.reason = reason.map(clipped);
            finding.at = Some(decided.at);
            finding.by = Some(decided.by.word().to_owned());
        }
    }
}

/// Take `next` over the same proposal, else append it, dropping the oldest past the bound.
pub(super) fn upsert(held: &mut Vec<Proposal>, next: Proposal) {
    match held
        .iter_mut()
        .find(|old| old.id == next.id && old.file == next.file)
    {
        // a batch is recorded again on every change: the decision keeps its first time
        Some(old) if old.decision == next.decision => {
            *old = Proposal {
                at: old.at.or(next.at),
                ..next
            };
        }
        Some(old) => *old = next,
        None => held.push(next),
    }
    let extra = held.len().saturating_sub(MAX_ITEMS);

    held.drain(..extra);
}
