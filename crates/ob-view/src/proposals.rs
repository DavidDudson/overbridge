//! The proposals view: the user's view of agent changes waiting on a decision.
//!
//! Carries the revision a decision binds to, so the user decides on what was shown.

use std::collections::BTreeMap;

use ob_proto::gui::{ProposalRow, Proposals};
use serde::Deserialize;

use crate::whole::whole;

/// Extra fields are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Stored {
    pub id: u64,
    pub rev: u64,
    #[serde(default)]
    pub dir: Option<String>,
    pub file: String,
    pub kind: String,
    pub why: String,
    pub diff: String,
    pub status: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub applied: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub batches: BTreeMap<String, Vec<Stored>>,
    /// Each proposed file as read now, by [`path_of`]; one absent here is not there.
    #[serde(default)]
    pub files: BTreeMap<String, Source>,
}

/// What reading a proposed file gave.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Text(String),
    Unreadable(String),
}

/// The key of a proposed file in [`Input::files`].
#[must_use]
pub fn path_of(dir: &str, file: &str) -> String {
    format!("{dir}/{file}")
}

impl Stored {
    /// Still to be decided.
    #[must_use]
    pub fn is_open(&self) -> bool {
        open(&self.status)
    }
}

/// The proposal in its whole file, or why only its hunks can be shown.
fn in_file(proposal: &Stored, files: &BTreeMap<String, Source>) -> Result<String, String> {
    if proposal.kind == "reply" {
        return Err("a reply has no file".to_owned());
    }
    let Some(dir) = &proposal.dir else {
        return Err("the proposal names no folder".to_owned());
    };
    let text = match files.get(&path_of(dir, &proposal.file)) {
        Some(Source::Text(text)) => text.as_str(),
        Some(Source::Unreadable(why)) => return Err(why.clone()),
        // a diff that only adds needs no file yet
        None if proposal.diff.contains("\n@@ -0,0 ") => "",
        None => return Err("the file is not there".to_owned()),
    };

    whole(&proposal.file, text, &proposal.diff, proposal.applied).map_err(str::to_owned)
}

/// Waits on the user: pending, or sent back with a change.
fn open(status: &str) -> bool {
    matches!(status, "pending" | "changed")
}

/// The open proposals, by workspace name, then number.
#[must_use]
pub fn proposals(input: Input) -> Proposals {
    let files = input.files;
    let mut rows: Vec<ProposalRow> = input
        .batches
        .into_iter()
        .flat_map(|(ws, stored)| {
            stored
                .into_iter()
                .filter(Stored::is_open)
                .map(|proposal| row(ws.clone(), proposal, &files))
                .collect::<Vec<_>>()
        })
        .collect();

    rows.sort_by(|left, right| (&left.ws, left.id).cmp(&(&right.ws, right.id)));

    Proposals {
        rows: within_reply(rows),
    }
}

/// What every row's whole file may take of the reply together; the window refuses one over 4 MiB.
const WHOLE_BUDGET: usize = 2 << 20;

fn within_reply(rows: Vec<ProposalRow>) -> Vec<ProposalRow> {
    rows.into_iter()
        .scan(WHOLE_BUDGET, |left, mut row| {
            let size = row
                .whole
                .as_deref()
                .and_then(|whole| serde_json::to_string(whole).ok())
                .map_or(0, |sent| sent.len());
            if let Some(rest) = left.checked_sub(size) {
                *left = rest;
            } else {
                row.whole = None;
                row.unshown = Some("too much is waiting to show this file whole".to_owned());
            }
            Some(row)
        })
        .collect()
}

fn row(ws: String, proposal: Stored, files: &BTreeMap<String, Source>) -> ProposalRow {
    let (whole, unshown) = match in_file(&proposal, files) {
        Ok(whole) => (Some(whole), None),
        Err(why) => (None, Some(why)),
    };

    ProposalRow {
        ws,
        id: proposal.id,
        rev: proposal.rev,
        dir: proposal.dir,
        file: proposal.file,
        kind: proposal.kind,
        why: proposal.why,
        diff: proposal.diff,
        status: proposal.status,
        note: proposal.note,
        applied: proposal.applied,
        error: proposal.error,
        whole,
        unshown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_past_the_reply_budget_fall_back_to_hunks() {
        let row = |id: u64| ProposalRow {
            ws: "ws1".to_owned(),
            id,
            rev: 1,
            dir: None,
            file: "a".to_owned(),
            kind: "docs".to_owned(),
            why: String::new(),
            diff: String::new(),
            status: "pending".into(),
            note: None,
            applied: false,
            error: None,
            whole: Some("x".repeat(900 << 10)),
            unshown: None,
        };

        let kept: Vec<bool> = within_reply(vec![row(1), row(2), row(3)])
            .iter()
            .map(|row| row.whole.is_some())
            .collect();

        assert_eq!(kept, [true, true, false]);
    }
}
