//! A proposed comment as a one-hunk unified diff that inserts it (`src/change-proposal-comments.ts`), so the comment step of
//! zero-comments mode goes through the same review as every other change.

use std::path::Path;

use crate::insert::{insert_comments, line_of};
use crate::proposal::{MAX_PER_FILE, Row, problem_with, read_proposals, rows_of};

const CONTEXT: usize = 3;

/// One comment as a proposal: the file, the reason and the diff that adds it.
#[derive(Debug, PartialEq, Eq)]
pub struct CommentPatch {
    pub file: String,
    pub why: String,
    pub diff: String,
}

/// The patches of a proposals file and how many proposals the per-file cap dropped.
#[derive(Debug, PartialEq, Eq)]
pub struct Patches {
    pub patches: Vec<CommentPatch>,
    pub dropped: usize,
}

/// Why a proposals file gives no patches.
#[derive(Debug, PartialEq, Eq)]
pub enum PatchError {
    /// Rows that cannot be comments: each problem is one line.
    Unusable(Vec<String>),
    /// The message the command prints after `overbridge: `.
    Failed(String),
}

fn real_lines(source: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = source.split('\n').collect();

    if source.ends_with('\n') {
        lines.pop();
    }

    lines
}

fn patch_of(source: &str, row: &Row) -> Result<String, PatchError> {
    let file = row.proposal.file.as_str();
    let inserted = insert_comments(source, file, std::slice::from_ref(row))
        .map_err(|failure| PatchError::Failed(failure.0))?;
    let after = real_lines(&inserted);
    let before = real_lines(source);
    let at = line_of(row).saturating_sub(1);
    let lead_from = at.saturating_sub(CONTEXT);
    let lead = before.get(lead_from..at).unwrap_or_default();
    let trail_to = at.saturating_add(CONTEXT).min(before.len());
    let trail = before.get(at..trail_to).unwrap_or_default();
    let start = at.saturating_sub(lead.len()).saturating_add(1);
    let count = lead.len().saturating_add(trail.len());
    let last_included = !source.ends_with('\n') && at.saturating_add(trail.len()) >= before.len();
    let added = after.get(at).copied().unwrap_or_default();
    let from = if count == 0 { 0 } else { start };
    let mut out = vec![
        format!("--- a/{file}"),
        format!("+++ b/{file}"),
        format!("@@ -{from},{count} +{start},{} @@", count.saturating_add(1)),
    ];

    out.extend(lead.iter().map(|line| format!(" {line}")));
    out.push(format!("+{added}"));
    out.extend(trail.iter().map(|line| format!(" {line}")));

    if last_included {
        out.push("\\ No newline at end of file".to_owned());
    }

    out.push(String::new());

    Ok(out.join("\n"))
}

/// The patches for the proposals in `file`, each against the source `read` gives for its file.
///
/// # Errors
///
/// A file that does not read, rows that are not usable comments, or a row `insert_comments` refuses.
pub fn comment_patches(
    file: &Path,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<Patches, PatchError> {
    let proposals = read_proposals(file).map_err(|failure| PatchError::Failed(failure.0))?;
    let capped = rows_of(proposals, MAX_PER_FILE);
    let problems: Vec<String> = capped
        .rows
        .iter()
        .filter_map(|row| problem_with(&row.proposal))
        .collect();

    if !problems.is_empty() {
        return Err(PatchError::Unusable(problems));
    }

    let mut patches = Vec::new();

    for row in &capped.rows {
        let name = row.proposal.file.as_str();
        let source =
            read(name).ok_or_else(|| PatchError::Failed(format!("{name}: no such file")))?;

        patches.push(CommentPatch {
            file: name.to_owned(),
            why: row.proposal.why.clone(),
            diff: patch_of(&source, row)?,
        });
    }

    Ok(Patches {
        patches,
        dropped: capped.dropped,
    })
}
