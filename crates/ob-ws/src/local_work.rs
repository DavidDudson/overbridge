//! A workspace's work that exists only on this machine, for the view and the pre-removal backup.
//!
//! One tree per repo, from a throwaway index, feeds lists, counts, digest and backup commits.
//!
//! A failed git read blocks the repo; it never reads as clean.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use ob_git::CliGit;
use ob_proto::gui::{LocalCommit, LocalFile, LocalWork, RepoLocalWork, SafeWork};
use ob_turn::snapshot::{Options, worktree_tree};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// A submodule or nested repository.
const GITLINK: &str = "160000";

/// Each read is time-limited; `None` when git cannot tell.
pub trait LocalGit {
    fn output(&self, wt: &Path, args: &[&str]) -> Option<String>;
    /// Includes untracked files; leaves the worktree's index untouched.
    fn tree(&self, wt: &Path) -> Option<String>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLocalGit;

impl LocalGit for SystemLocalGit {
    fn output(&self, wt: &Path, args: &[&str]) -> Option<String> {
        CliGit::default().output(wt, args)
    }

    fn tree(&self, wt: &Path) -> Option<String> {
        worktree_tree(wt, &Options::default())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalClaim {
    pub repo: String,
    pub pr: Option<u64>,
    /// From `repos.toml`, else the bare clone's `HEAD`.
    pub base: Option<String>,
}

/// The commit and tree it was read from are `None` when git could not say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub work: RepoLocalWork,
    pub head: Option<String>,
    pub tree: Option<String>,
}

/// In repo name order; `None` when the workspace cannot be read.
#[must_use]
pub fn local_claims(meta: &Path, ws: &str) -> Option<Vec<LocalClaim>> {
    let text = std::fs::read_to_string(meta.join("state.json")).ok()?;
    let state: Value = serde_json::from_str(&text).ok()?;
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;
    let bases = configured_branches(meta);
    let mut claims: Vec<LocalClaim> = repos
        .iter()
        .map(|(repo, claim)| LocalClaim {
            repo: repo.clone(),
            pr: claim.get("pr").and_then(Value::as_u64).filter(|pr| *pr > 0),
            base: bases
                .get("repos")
                .and_then(|table| table.get(repo)?.get("default_branch")?.as_str())
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        })
        .collect();
    claims.sort_by(|left, right| left.repo.cmp(&right.repo));

    Some(claims)
}

/// Empty when unreadable.
fn configured_branches(meta: &Path) -> toml::Table {
    meta.parent()
        .and_then(|root| std::fs::read_to_string(root.join("repos.toml")).ok())
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

/// A claim without a worktree holds nothing.
#[must_use]
pub fn snapshots(git: &impl LocalGit, dir: &Path, claims: &[LocalClaim]) -> Vec<Snapshot> {
    claims
        .iter()
        .filter(|claim| dir.join(&claim.repo).exists())
        .map(|claim| snapshot(git, &dir.join(&claim.repo), claim))
        .collect()
}

#[must_use]
pub fn local_work(ws: &str, snapshots: Vec<Snapshot>) -> LocalWork {
    LocalWork {
        ws: ws.to_owned(),
        digest: digest(&snapshots),
        repos: snapshots
            .into_iter()
            .map(|snapshot| snapshot.work)
            .collect(),
    }
}

#[must_use]
pub fn digest(snapshots: &[Snapshot]) -> String {
    let mut hasher = Sha256::new();

    for snapshot in snapshots {
        for part in [
            Some(&snapshot.work.repo),
            snapshot.head.as_ref(),
            snapshot.tree.as_ref(),
        ] {
            hasher.update(part.map_or("", String::as_str));
            hasher.update([0]);
        }
    }

    hasher
        .finalize()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            // writing to a String cannot fail
            let _infallible = write!(hex, "{byte:02x}");
            hex
        })
}

fn snapshot(git: &impl LocalGit, wt: &Path, claim: &LocalClaim) -> Snapshot {
    let line = |args: &[&str]| {
        git.output(wt, args)
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    };
    let mut work = RepoLocalWork {
        repo: claim.repo.clone(),
        branch: line(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
        commits: Vec::new(),
        uncommitted: Vec::new(),
        untracked: Vec::new(),
        safe: SafeWork {
            commits: None,
            pr: claim.pr,
            review_comments: None,
        },
        blocked: None,
    };
    let head = line(&["rev-parse", "--verify", "HEAD"]);
    let tree = git.tree(wt);
    let read = head
        .as_deref()
        .zip(tree.as_deref())
        .ok_or_else(|| "git could not read the worktree".to_owned())
        .and_then(|(head, tree)| fill(git, wt, (head, tree), claim.base.as_deref(), &mut work));
    work.blocked = read.err();

    Snapshot { work, head, tree }
}

/// The error is why a backup cannot hold the repo.
fn fill(
    git: &impl LocalGit,
    wt: &Path,
    (head, tree): (&str, &str),
    base: Option<&str>,
    work: &mut RepoLocalWork,
) -> Result<(), String> {
    let read = |args: &[&str]| {
        git.output(wt, args)
            .ok_or_else(|| format!("git {} failed", args.first().copied().unwrap_or_default()))
    };

    work.commits = commits(&read(&[
        "log",
        "--no-show-signature",
        "-z",
        "--format=%H%x00%s",
        head,
        "--not",
        "--remotes",
    ])?);
    work.safe.commits = pushed_commits(git, wt, (head, base), work.commits.len());

    let others = read(&["ls-files", "-z", "--others", "--exclude-standard"])?;
    let others: BTreeSet<&str> = others.split('\0').filter(|path| !path.is_empty()).collect();
    let numstat = read(&["diff", "--numstat", "-z", "--no-renames", head, tree, "--"])?;

    for file in files(&numstat) {
        if others.contains(file.path.as_str()) {
            work.untracked.push(file);
        } else {
            work.uncommitted.push(file);
        }
    }

    if let Some(nested) = others.iter().find(|path| path.ends_with('/')) {
        return Err(format!("{nested} is a repository of its own"));
    }
    let raw = read(&["diff", "--raw", "-z", "--no-renames", head, tree, "--"])?;

    if names_gitlink(&raw) {
        return Err("a submodule or nested repository changed".to_owned());
    }
    // Removing the worktree deletes the submodule's object store, and with it a commit only the backup would name.
    let history = read(&[
        "log",
        "--no-show-signature",
        "--raw",
        "--no-renames",
        "--diff-merges=first-parent",
        "--format=",
        "-z",
        head,
        "--not",
        "--remotes",
    ])?;

    if names_gitlink(&history) {
        return Err("an unpushed commit moves a submodule".to_owned());
    }
    let changed: BTreeSet<&str> = work
        .uncommitted
        .iter()
        .chain(&work.untracked)
        .map(|file| file.path.as_str())
        .collect();

    check_status(
        &read(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--no-renames",
            "--ignore-submodules=none",
        ])?,
        &changed,
    )
}

fn names_gitlink(raw: &str) -> bool {
    raw.split('\0')
        .map(str::trim_start)
        .filter(|record| record.starts_with(':'))
        .any(|record| {
            record
                .split(' ')
                .take(2)
                .any(|mode| mode.ends_with(GITLINK))
        })
}

/// A commit would lose unmerged state; the tree holds no submodule changes, nor a staged change whose file is back at `HEAD` or gone (`changed`: paths that differ).
fn check_status(status: &str, changed: &BTreeSet<&str>) -> Result<(), String> {
    status
        .split('\0')
        .try_for_each(|record| check_record(record, changed))
}

/// `1 XY sub mH mI mW hH hI path`.
fn check_record(record: &str, changed: &BTreeSet<&str>) -> Result<(), String> {
    let mut words = record.splitn(9, ' ');
    let (kind, state, sub) = (words.next(), words.next(), words.next());

    if kind == Some("u") {
        return Err("the merge has unresolved paths".to_owned());
    }

    if kind != Some("1") {
        return Ok(());
    }

    if sub.is_some_and(|sub| sub.starts_with('S')) {
        return Err("a submodule holds changes".to_owned());
    }
    let index_only = state.is_some_and(|state| !state.contains('.'))
        && words.nth(5).is_some_and(|path| !changed.contains(path));

    if index_only {
        return Err("a staged change is not in the files on disk".to_owned());
    }

    Ok(())
}

fn pushed_commits(
    git: &impl LocalGit,
    wt: &Path,
    (head, base): (&str, Option<&str>),
    unpushed: usize,
) -> Option<u64> {
    let common = git.output(
        wt,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let git_dir = format!("--git-dir={}", common.trim());
    let default = match base {
        Some(name) => name.to_owned(),
        None => git.output(wt, &[&git_dir, "symbolic-ref", "--short", "HEAD"])?,
    };
    let range = format!("refs/remotes/origin/{}..{head}", default.trim());
    let ahead: u64 = git
        .output(wt, &["rev-list", "--count", &range])?
        .trim()
        .parse()
        .ok()?;

    Some(ahead.saturating_sub(u64::try_from(unpushed).ok()?))
}

fn commits(log: &str) -> Vec<LocalCommit> {
    let mut fields = log.split('\0');
    let mut commits = Vec::new();

    while let (Some(sha), Some(subject)) = (fields.next(), fields.next()) {
        if !sha.is_empty() {
            commits.push(LocalCommit {
                sha: sha.to_owned(),
                subject: subject.to_owned(),
            });
        }
    }

    commits
}

/// `-` (binary) is no count.
fn files(numstat: &str) -> Vec<LocalFile> {
    numstat
        .split('\0')
        .filter_map(|record| {
            let mut columns = record.splitn(3, '\t');
            let (added, removed, path) = (columns.next()?, columns.next()?, columns.next()?);

            Some(LocalFile {
                path: path.to_owned(),
                added: added.parse().ok(),
                removed: removed.parse().ok(),
            })
        })
        .collect()
}
