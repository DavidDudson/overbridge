//! What approving, denying and editing a proposal do to the working tree: `git apply` of its diff forward or backward
//! (`src/change-proposal-apply.ts`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_spawn::capture;

const APPLY_LIMIT: Duration = Duration::from_secs(30);

/// How a diff is run against the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    Apply,
    Revert,
    CheckApply,
    CheckRevert,
    /// Applies only where every context line matches.
    Exact,
    /// Whether the tree already holds the change, every context line included.
    Held,
}

impl ApplyMode {
    const fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Apply | Self::Exact => &[],
            Self::Revert => &["-R"],
            Self::CheckApply => &["--check"],
            Self::CheckRevert | Self::Held => &["-R", "--check"],
        }
    }

    const fn is_strict(self) -> bool {
        matches!(self, Self::Exact | Self::Held)
    }
}

/// What git said when it refused.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct Refused(String);

fn attempt(dir: &Path, patch: &Path, mode: ApplyMode, context: &[&str]) -> Result<(), Refused> {
    let mut command = Command::new("git");

    command
        .arg("-C")
        .arg(dir)
        .args(["apply", "--recount", "--whitespace=nowarn"])
        .args(mode.flags())
        .args(context)
        .arg(patch);

    match capture(&mut command, APPLY_LIMIT) {
        Ok(done) if done.success => Ok(()),
        Ok(done) => {
            let said = if done.stderr.is_empty() {
                done.stdout
            } else {
                done.stderr
            };

            Err(Refused(
                said.lines()
                    .next()
                    .filter(|first| !first.is_empty())
                    .unwrap_or("git apply failed")
                    .to_owned(),
            ))
        }
        Err(error) => Err(Refused(error.to_string())),
    }
}

/// Runs the diff against the repo at `dir`; the error git gave, or none when it went through.
///
/// Two comments proposed a line apart
/// each carry the other's lines as context, so a refusal is tried again asking for one line of context.
#[must_use]
pub fn apply_diff(dir: &Path, diff: &str, mode: ApplyMode) -> Option<String> {
    let Ok(scratch) = tempfile::tempdir() else {
        return Some("cannot make a scratch folder".to_owned());
    };
    let patch = scratch.path().join("change.patch");
    let body = if diff.ends_with('\n') {
        diff.to_owned()
    } else {
        format!("{diff}\n")
    };

    if let Err(error) = std::fs::write(&patch, body) {
        return Some(error.to_string());
    }

    match attempt(dir, &patch, mode, &[]) {
        Ok(()) => None,
        Err(first) if mode.is_strict() => Some(first.to_string()),
        Err(first) => attempt(dir, &patch, mode, &["-C1"])
            .err()
            .map(|_| first.to_string()),
    }
}

/// The top of the git repo holding `dir`, none outside one.
#[must_use]
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let mut command = Command::new("git");

    command
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"]);

    let done = capture(&mut command, APPLY_LIMIT)
        .ok()
        .filter(|done| done.success)?;

    (!done.stdout.is_empty()).then(|| PathBuf::from(done.stdout))
}
