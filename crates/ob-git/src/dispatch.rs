//! `Git`: per-operation choice between gix and the CLI. A gix answer of "cannot tell" falls through to the CLI,
//! so a repo layout gix does not read costs time, never correctness.

use std::path::Path;

use crate::{CliGit, GitRead, GitWrite, GixGit, Numstat};

/// Which implementation answers an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Gix,
    Cli,
}

/// The backend per read. Defaults come from the benchmark table in `docs/architecture.md`: gix only where it
/// is at most half the CLI time and agrees with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backends {
    pub current_branch: Backend,
    pub head: Backend,
    pub head_sha: Backend,
    pub head_time_ms: Backend,
    pub is_dirty: Backend,
    pub changed_files: Backend,
    pub contained_in_pr_head: Backend,
    pub has_stash: Backend,
    pub has_unpushed: Backend,
    pub commits_past: Backend,
    pub merge_base: Backend,
}

impl Backends {
    pub const ALL_CLI: Self = Self::all(Backend::Cli);
    pub const ALL_GIX: Self = Self::all(Backend::Gix);

    const fn all(backend: Backend) -> Self {
        Self {
            current_branch: backend,
            head: backend,
            head_sha: backend,
            head_time_ms: backend,
            is_dirty: backend,
            changed_files: backend,
            contained_in_pr_head: backend,
            has_stash: backend,
            has_unpushed: backend,
            commits_past: backend,
            merge_base: backend,
        }
    }

    /// gix where the benchmark shows it at most half the CLI time on every repo measured. `is_dirty` and
    /// `changed_files` have no gix path (gix status reads differ from `status --porcelain` on untracked
    /// files), and the two revision walks (`has_unpushed`, `commits_past`) are slower than the CLI on a
    /// repo with many refs or a long history, so all four stay on the CLI.
    pub const BENCHMARKED: Self = Self {
        current_branch: Backend::Gix,
        head: Backend::Gix,
        head_sha: Backend::Gix,
        head_time_ms: Backend::Gix,
        is_dirty: Backend::Cli,
        changed_files: Backend::Cli,
        contained_in_pr_head: Backend::Gix,
        has_stash: Backend::Gix,
        has_unpushed: Backend::Cli,
        commits_past: Backend::Cli,
        merge_base: Backend::Gix,
    };
}

impl Default for Backends {
    fn default() -> Self {
        Self::BENCHMARKED
    }
}

/// Reads per `Backends`, writes always on the CLI.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::partial_pub_fields,
    reason = "the backend choice is public; the clients are not"
)]
pub struct Git {
    pub backends: Backends,
    cli: CliGit,
    gix: GixGit,
}

impl Git {
    #[must_use]
    pub const fn new(backends: Backends, cli: CliGit) -> Self {
        Self {
            backends,
            cli,
            gix: GixGit,
        }
    }
}

fn exists(wt: &Path) -> bool {
    wt.exists()
}

impl GitRead for Git {
    fn current_branch(&self, wt: &Path) -> Option<String> {
        if self.backends.current_branch == Backend::Gix
            && exists(wt)
            && let Some(branch) = self.gix.current_branch(wt)
        {
            return branch;
        }

        self.cli.current_branch(wt)
    }

    fn head(&self, wt: &Path) -> String {
        if self.backends.head == Backend::Gix
            && exists(wt)
            && let Some(branch) = self.gix.current_branch(wt)
        {
            return branch.unwrap_or_else(|| {
                format!("detached@{}", self.gix.short_head(wt).unwrap_or_default())
            });
        }

        self.cli.head(wt)
    }

    fn head_sha(&self, wt: &Path) -> Option<String> {
        if self.backends.head_sha == Backend::Gix
            && exists(wt)
            && let Some(sha) = self.gix.head_sha(wt)
        {
            return Some(sha);
        }

        self.cli.head_sha(wt)
    }

    fn head_time_ms(&self, wt: &Path) -> Option<i64> {
        if self.backends.head_time_ms == Backend::Gix
            && exists(wt)
            && let Some(time_ms) = self.gix.head_time_ms(wt)
        {
            return Some(time_ms);
        }

        self.cli.head_time_ms(wt)
    }

    fn is_dirty(&self, wt: &Path) -> bool {
        self.cli.is_dirty(wt)
    }

    fn changed_files(&self, wt: &Path, max: usize) -> Vec<String> {
        self.cli.changed_files(wt, max)
    }

    fn contained_in_pr_head(&self, wt: &Path, pr_head: &str) -> bool {
        if self.backends.contained_in_pr_head == Backend::Gix
            && exists(wt)
            && let Some(contained) = self.gix.contained_in_pr_head(wt, pr_head)
        {
            return contained;
        }

        self.cli.contained_in_pr_head(wt, pr_head)
    }

    fn has_stash(&self, wt: &Path, branches: &[Option<&str>]) -> bool {
        if self.backends.has_stash == Backend::Gix && exists(wt) {
            let current = self.current_branch(wt);
            let mut names: Vec<&str> = branches
                .iter()
                .flatten()
                .copied()
                .filter(|branch| !branch.is_empty())
                .collect();
            names.push(current.as_deref().unwrap_or("(no branch)"));

            if let Some(branch) = self.gix.has_stash(wt, &names) {
                return branch;
            }
        }

        self.cli.has_stash(wt, branches)
    }

    fn has_unpushed(&self, wt: &Path) -> bool {
        if self.backends.has_unpushed == Backend::Gix
            && exists(wt)
            && let Some(unpushed) = self.gix.has_unpushed(wt)
        {
            return unpushed;
        }

        self.cli.has_unpushed(wt)
    }

    fn commits_past(&self, wt: &Path, reference: &str) -> Option<u32> {
        if self.backends.commits_past == Backend::Gix
            && exists(wt)
            && let Some(count) = self.gix.commits_past(wt, reference)
        {
            return Some(count);
        }

        self.cli.commits_past(wt, reference)
    }

    fn merge_base(&self, wt: &Path, left: &str, right: &str) -> Option<String> {
        if self.backends.merge_base == Backend::Gix
            && exists(wt)
            && let Some(base) = self.gix.merge_base(wt, left, right)
        {
            return Some(base);
        }

        self.cli.merge_base(wt, left, right)
    }

    /// CLI only: `git diff -M` rename detection and unified output are what `ob-diff` parses, and the in-process
    /// tree diff offers neither, so there is no gix path to measure.
    fn numstat(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<Numstat> {
        self.cli.numstat(wt, base, target)
    }

    fn unified(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<String> {
        self.cli.unified(wt, base, target)
    }
}

impl GitWrite for Git {
    fn fetch(&self, wt: &Path) -> bool {
        self.cli.fetch(wt)
    }

    fn switch_to(&self, wt: &Path, branch: &str, base: &str) -> bool {
        self.cli.switch_to(wt, branch, base)
    }

    fn add_worktree(&self, repo: &Path, path: &Path, commit_ish: &str) -> bool {
        self.cli.add_worktree(repo, path, commit_ish)
    }

    fn remove_worktree(&self, repo: &Path, path: &Path, force: bool) -> bool {
        self.cli.remove_worktree(repo, path, force)
    }

    fn commit(&self, wt: &Path, message: &str) -> bool {
        self.cli.commit(wt, message)
    }

    fn push(&self, wt: &Path, branch: &str) -> bool {
        self.cli.push(wt, branch)
    }
}
