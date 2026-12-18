//! One hunk as a patch `git apply` takes, for stage, unstage and revert. Running git is the caller's: this module
//! only builds the text and names the arguments.

use ob_diff::{FileDiff, FileStatus};

/// What applying a hunk does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchAction {
    /// Adds the hunk of the working-tree diff to the index.
    Stage,
    /// Takes the hunk of the staged diff out of the index.
    Unstage,
    /// Undoes the hunk of the working-tree diff in the files.
    Revert,
}

impl PatchAction {
    /// The arguments of `git apply` that do it, with the patch on stdin.
    #[must_use]
    pub const fn git_args(self) -> &'static [&'static str] {
        match self {
            Self::Stage => &["apply", "--cached", "--recount", "-"],
            Self::Unstage => &["apply", "--cached", "--reverse", "--recount", "-"],
            Self::Revert => &["apply", "--reverse", "--recount", "-"],
        }
    }
}

/// A patch of hunk `hunk` of `file` alone. `None` for a binary file, a rename (its paths differ, so one hunk
/// alone would not apply as a rename) and a hunk that is not there.
#[must_use]
pub fn hunk_patch(file: &FileDiff, hunk: usize) -> Option<String> {
    if file.binary || file.status == FileStatus::Renamed {
        return None;
    }
    let body = file.hunks.get(hunk)?;
    let (old, new) = match file.status {
        FileStatus::Added => ("/dev/null".to_owned(), format!("b/{}", file.path)),
        FileStatus::Deleted => (format!("a/{}", file.old_path), "/dev/null".to_owned()),
        FileStatus::Modified | FileStatus::Renamed => {
            (format!("a/{}", file.old_path), format!("b/{}", file.path))
        }
    };
    let mut patch = format!(
        "diff --git a/{} b/{}\n--- {old}\n+++ {new}\n{}\n",
        file.old_path, file.path, body.header
    );
    for line in &body.lines {
        patch.push(match line.kind {
            ob_diff::LineKind::Context => ' ',
            ob_diff::LineKind::Removed => '-',
            ob_diff::LineKind::Added => '+',
        });
        patch.push_str(&line.text);
        patch.push('\n');
    }
    Some(patch)
}
