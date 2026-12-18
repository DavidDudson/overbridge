//! The git questions `icebox --prune` and `--drop-worktree` ask about a path: is it ignored, is it tracked, and what ignored
//! files would removing the worktree lose. Each runs the CLI under the time limit, as `prunable` and `ignoredLeft` of `src/icebox.ts` did.

use std::path::Path;

use crate::cli::CliGit;

/// Whether git tracks a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracked {
    No,
    Yes,
    /// git failed or ran out of time, so it could not say.
    Unknown,
}

impl CliGit {
    /// Whether `path` (repo-relative, no pathspec magic) is ignored by git. `check-ignore` takes no pathspec magic, so the caller refused the characters that would trigger it.
    #[must_use]
    pub fn is_ignored(&self, wt: &Path, path: &str) -> bool {
        self.run_in(wt, &["check-ignore", "-q", "--", path])
            .is_some_and(|run| run.ok)
    }

    /// Whether git tracks `path`, read as a literal path.
    #[must_use]
    pub fn tracked(&self, wt: &Path, path: &str) -> Tracked {
        match self.run_in(wt, &["--literal-pathspecs", "ls-files", "--", path]) {
            Some(run) if run.ok && run.text().is_empty() => Tracked::No,
            Some(run) if run.ok => Tracked::Yes,
            _unreadable => Tracked::Unknown,
        }
    }

    /// The ignored, untracked top-level entries of `wt` as git lists them (a folder ends in `/`); `None` when git cannot list them.
    #[must_use]
    pub fn ignored_untracked(&self, wt: &Path) -> Option<Vec<String>> {
        let run = self
            .run_in(
                wt,
                &[
                    "ls-files",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                ],
            )
            .filter(|run| run.ok)?;

        Some(
            run.text()
                .split('\n')
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
        )
    }
}
