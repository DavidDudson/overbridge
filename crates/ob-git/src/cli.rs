//! The `git` CLI backend: every call has a time limit, and a spawn failure, timeout or non-zero exit reads as "git could not tell".

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::prune::Tracked;
use crate::run::capture;
use crate::{GitRead, GitWrite, Numstat, parse_numstat};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub(crate) struct Run {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
}

impl Run {
    pub(crate) fn text(&self) -> &str {
        self.stdout.trim()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CliGit {
    timeout: Duration,
    fetch: Duration,
}

impl Default for CliGit {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            fetch: FETCH_TIMEOUT,
        }
    }
}

impl CliGit {
    #[must_use]
    pub const fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            fetch: FETCH_TIMEOUT,
        }
    }

    /// The limit on the fetch of a missing PR head.
    #[must_use]
    pub const fn fetch_within(self, fetch: Duration) -> Self {
        Self { fetch, ..self }
    }

    /// `None` when it cannot run, fails or times out.
    #[must_use]
    pub fn output(&self, wt: &Path, args: &[&str]) -> Option<String> {
        self.run_in(wt, args)
            .filter(|run| run.ok)
            .map(|run| run.stdout)
    }

    pub(crate) fn run_in(&self, wt: &Path, args: &[&str]) -> Option<Run> {
        exec(Some(wt), args, self.timeout)
    }

    fn run_ok(&self, wt: &Path, args: &[&str]) -> bool {
        self.run_in(wt, args).is_some_and(|output| output.ok)
    }

    /// The commits of HEAD that add something to neither `pr_head` nor `origin/HEAD`, as `<short sha> <subject>`, oldest
    /// first. A patch `pr_head` already holds (a rebased copy) and a merge with no hand-made change add nothing, nor
    /// do commits `pr_head` holds squashed into one.
    ///
    /// Fetches `pr_head` from origin when missing. `None` when git cannot tell; a missing worktree holds nothing.
    #[must_use]
    pub fn leftover_commits(&self, wt: &Path, pr_head: &str) -> Option<Vec<String>> {
        if !wt.exists() {
            return Some(Vec::new());
        }
        let commit = format!("{pr_head}^{{commit}}");

        if !self.run_ok(wt, &["cat-file", "-e", &commit]) {
            let fetched = exec(
                Some(wt),
                &["fetch", "--quiet", "origin", pr_head],
                self.fetch,
            )
            .is_some_and(|output| output.ok);

            if !fetched {
                return None;
            }
        }
        let mainline = self.mainline(wt);
        let bases: Vec<&str> = [Some(pr_head), mainline.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let mut range = vec!["rev-list", "--reverse", "--parents", "HEAD", "--not"];
        range.extend(&bases);
        let listed = self.output(wt, &range)?;

        if listed.trim().is_empty() {
            return Some(Vec::new());
        }
        // only against the PR head: a patch the default branch took may since have been reverted there
        let theirs: HashSet<String> = self
            .patches(wt, &format!("HEAD..{pr_head}"))?
            .into_iter()
            .map(|(_, patch)| patch)
            .collect();
        let squashed = self.squashed(wt, pr_head, &listed, &theirs)?;
        let held: HashSet<String> = self
            .patches(wt, &format!("{pr_head}..HEAD"))?
            .into_iter()
            .filter(|(_, patch)| theirs.contains(patch))
            .map(|(sha, _)| sha)
            .collect();

        listed
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let sha = words.next()?;

                if squashed.contains(sha) {
                    return None;
                }
                let adds = match words.count() {
                    2 => self
                        .output(
                            wt,
                            &[
                                "log",
                                "-1",
                                "--format=",
                                "--remerge-diff",
                                "--no-ext-diff",
                                "--no-textconv",
                                sha,
                            ],
                        )
                        .map(|diff| !diff.trim().is_empty()),
                    parents => Some(parents > 2 || !held.contains(sha)),
                };

                match adds {
                    Some(false) => None,
                    Some(true) => Some(
                        self.output(wt, &["log", "-1", "--format=%h %s", sha])
                            .map(|name| name.trim().to_owned()),
                    ),
                    None => Some(None),
                }
            })
            .collect()
    }

    /// The remote ref of the default branch: `origin/HEAD`, else the branch a bare clone's own HEAD names.
    fn mainline(&self, wt: &Path) -> Option<String> {
        let exists = |name: &str| self.run_ok(wt, &["cat-file", "-e", &format!("{name}^0")]);
        let of_bare = || {
            let common = self.output(wt, &["rev-parse", "--git-common-dir"])?;
            let dir = format!("--git-dir={}", common.trim());
            let bare = self.output(wt, &[&dir, "rev-parse", "--is-bare-repository"])?;
            let head = self.output(wt, &[&dir, "symbolic-ref", "HEAD"])?;
            let branch = head.trim().strip_prefix("refs/heads/")?;

            (bare.trim() == "true").then(|| format!("refs/remotes/origin/{branch}"))
        };

        Some("refs/remotes/origin/HEAD".to_owned())
            .filter(|name| exists(name))
            .or_else(|| of_bare().filter(|name| exists(name)))
    }

    /// The commits of `listed` that one of `theirs` holds squashed: those up to the oldest whose whole change since it
    /// left `pr_head` is that patch, as a lower stack layer lands. A later commit and its revert are not covered.
    fn squashed(
        &self,
        wt: &Path,
        pr_head: &str,
        listed: &str,
        theirs: &HashSet<String>,
    ) -> Option<HashSet<String>> {
        for line in listed.lines() {
            let Some(tip) = line.split_whitespace().next() else {
                continue;
            };
            let whole = self.output(
                wt,
                &[
                    "diff",
                    "--binary",
                    "--no-ext-diff",
                    "--no-textconv",
                    &format!("{pr_head}...{tip}"),
                ],
            )?;
            let patch = comparable(&whole);

            if !patch.is_empty() && theirs.contains(&patch) {
                let held = self.output(wt, &["rev-list", tip])?;

                return Some(held.lines().map(str::to_owned).collect());
            }
        }

        Some(HashSet::new())
    }

    /// Each non-merge commit of `range` with what it changes, whitespace included.
    fn patches(&self, wt: &Path, range: &str) -> Option<Vec<(String, String)>> {
        let log = self.output(
            wt,
            &[
                "log",
                "--no-merges",
                "--format=%x00%H",
                "-p",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                range,
            ],
        )?;

        Some(
            log.split('\0')
                .filter_map(|entry| entry.split_once('\n'))
                .map(|(sha, patch)| (sha.to_owned(), comparable(patch)))
                .collect(),
        )
    }

    /// `origin`'s fetch URL; `None` without that remote.
    #[must_use]
    pub fn remote_url(&self, wt: &Path) -> Option<String> {
        let output = self.run_in(wt, &["remote", "get-url", "origin"])?;

        Some(output.text().to_owned()).filter(|url| output.ok && !url.is_empty())
    }

    /// `path` is repo-relative. `check-ignore` takes no pathspec magic, so the caller refused the characters that would trigger it.
    #[must_use]
    pub fn is_ignored(&self, wt: &Path, path: &str) -> bool {
        self.run_in(wt, &["check-ignore", "-q", "--", path])
            .is_some_and(|run| run.ok)
    }

    /// Read as a literal path.
    #[must_use]
    pub fn tracked(&self, wt: &Path, path: &str) -> Tracked {
        match self.run_in(wt, &["--literal-pathspecs", "ls-files", "--", path]) {
            Some(run) if run.ok && run.text().is_empty() => Tracked::No,
            Some(run) if run.ok => Tracked::Yes,
            _unreadable => Tracked::Unknown,
        }
    }

    /// Top-level entries only; a folder ends in `/`. `None` when git cannot list them.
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

/// `patch` without what a rebase alone changes: line numbers and blob ids. The ids stay when the text is not UTF-8,
/// where the decoded lines can match though the bytes differ.
fn comparable(patch: &str) -> String {
    let lossy = patch.contains(char::REPLACEMENT_CHARACTER);

    patch
        .split('\n')
        .filter(|line| !line.is_empty() && (lossy || !line.starts_with("index ")))
        .map(|line| if line.starts_with("@@ ") { "@@" } else { line })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `None` when it could not run or timed out.
fn exec(cwd: Option<&Path>, args: &[&str], timeout: Duration) -> Option<Run> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    ob_meter::count_spawn("git", args);
    let output = capture(cmd, timeout).ok()?;

    Some(Run {
        ok: output.ok,
        stdout: output.stdout,
    })
}

impl GitRead for CliGit {
    fn current_branch(&self, wt: &Path) -> Option<String> {
        if !wt.exists() {
            return None;
        }
        let output = self.run_in(wt, &["branch", "--show-current"])?;

        Some(output.text().to_owned()).filter(|branch| !branch.is_empty())
    }

    fn head(&self, wt: &Path) -> String {
        if !wt.exists() {
            return "(missing)".to_owned();
        }

        self.current_branch(wt).unwrap_or_else(|| {
            let short = self
                .run_in(wt, &["rev-parse", "--short", "HEAD"])
                .map_or_default(|output| output.text().to_owned());

            format!("detached@{short}")
        })
    }

    fn head_sha(&self, wt: &Path) -> Option<String> {
        if !wt.exists() {
            return None;
        }
        let output = self.run_in(wt, &["rev-parse", "HEAD"])?;

        Some(output.text().to_owned()).filter(|sha| output.ok && !sha.is_empty())
    }

    fn head_time_ms(&self, wt: &Path) -> Option<i64> {
        if !wt.exists() {
            return None;
        }
        let output = self.run_in(wt, &["log", "-1", "--format=%ct"])?;
        let secs: i64 = output.text().parse().ok().filter(|_| output.ok)?;

        secs.checked_mul(1000)
    }

    fn is_dirty(&self, wt: &Path) -> bool {
        wt.exists()
            && self
                .run_in(wt, &["status", "--porcelain"])
                .is_some_and(|output| !output.text().is_empty())
    }

    fn changed_files(&self, wt: &Path, max: usize) -> Vec<String> {
        if !wt.exists() {
            return Vec::new();
        }
        let Some(out) = self
            .run_in(wt, &["status", "--porcelain", "--branch", "-z"])
            .filter(|output| output.ok)
        else {
            return Vec::new();
        };
        let mut records = out.stdout.split('\0').skip(1);
        let mut changed = Vec::new();

        while changed.len() < max {
            let Some(rec) = records.next() else { break };

            if rec.is_empty() {
                continue;
            }
            changed.push(rec.to_owned());

            if is_rename_or_copy(rec) {
                records.next();
            }
        }

        changed
    }

    fn contained_in_pr_head(&self, wt: &Path, pr_head: &str) -> bool {
        self.leftover_commits(wt, pr_head)
            .is_some_and(|left| left.is_empty())
    }

    fn has_stash(&self, wt: &Path, branches: &[Option<&str>]) -> bool {
        if !wt.exists() {
            return false;
        }
        let Some(list) = self
            .run_in(wt, &["stash", "list", "--format=%gs"])
            .filter(|output| output.ok)
        else {
            return true;
        };
        let current = self.current_branch(wt);
        let mut names: Vec<&str> = branches
            .iter()
            .flatten()
            .copied()
            .filter(|branch| !branch.is_empty())
            .collect();
        names.push(current.as_deref().unwrap_or("(no branch)"));

        stash_mentions(list.text(), &names)
    }

    fn has_unpushed(&self, wt: &Path) -> bool {
        if !wt.exists() {
            return false;
        }

        self.run_in(wt, &["rev-list", "--count", "HEAD", "--not", "--remotes"])
            .is_none_or(|output| !output.ok || output.text() != "0")
    }

    fn commits_past(&self, wt: &Path, reference: &str) -> Option<u32> {
        if !wt.exists() {
            return None;
        }
        let range = format!("{reference}..HEAD");
        let output = self.run_in(wt, &["rev-list", "--count", &range])?;

        if !output.ok
            || output.text().is_empty()
            || !output.text().bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }

        output.text().parse().ok()
    }

    fn merge_base(&self, wt: &Path, left: &str, right: &str) -> Option<String> {
        let output = self.run_in(wt, &["merge-base", left, right])?;

        Some(output.text().to_owned()).filter(|sha| output.ok && !sha.is_empty())
    }

    fn numstat(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<Numstat> {
        let run = self.run_in(wt, &diff_args("--numstat", base, target))?;

        run.ok.then(|| parse_numstat(&run.stdout))
    }

    fn unified(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<String> {
        let run = self.run_in(wt, &diff_args("--no-color", base, target))?;

        run.ok.then_some(run.stdout)
    }
}

/// A `status --porcelain` rename or copy record (`R  new`, ` C new`) is followed by its source path as its own record.
fn diff_args<'a>(mode: &'a str, base: &'a str, target: Option<&'a str>) -> Vec<&'a str> {
    let mut args = vec![
        "-c",
        "core.quotepath=off",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "-M",
        mode,
        base,
    ];
    args.extend(target);
    args.push("--");

    args
}

fn is_rename_or_copy(rec: &str) -> bool {
    let mut chars = rec.chars();
    let (first, second) = (chars.next(), chars.next());

    matches!(first, Some('R' | 'C')) || matches!(second, Some('R' | 'C'))
}

/// Whether a `git stash list --format=%gs` line names one of `branches`.
pub(crate) fn stash_mentions(list: &str, branches: &[&str]) -> bool {
    list.lines().any(|line| {
        branches.iter().any(|branch| {
            line.strip_prefix("On ").is_some_and(|rest| {
                rest.strip_prefix(*branch)
                    .is_some_and(|tail| tail.starts_with(':'))
            }) || line.strip_prefix("WIP on ").is_some_and(|rest| {
                rest.strip_prefix(*branch)
                    .is_some_and(|tail| tail.starts_with(':'))
            })
        })
    })
}

impl GitWrite for CliGit {
    fn fetch(&self, wt: &Path) -> bool {
        exec(
            Some(wt),
            &["fetch", "--quiet", "--all", "--prune"],
            FETCH_TIMEOUT,
        )
        .is_some_and(|output| output.ok)
    }

    fn switch_to(&self, wt: &Path, branch: &str, base: &str) -> bool {
        if self.run_ok(
            wt,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        ) {
            return self.run_ok(wt, &["switch", branch]);
        }

        if self.run_ok(
            wt,
            &[
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{branch}"),
            ],
        ) {
            return self.run_ok(
                wt,
                &[
                    "switch",
                    "-c",
                    branch,
                    "--track",
                    &format!("origin/{branch}"),
                ],
            );
        }

        self.run_ok(wt, &["switch", "--no-track", "-c", branch, base])
    }

    fn add_worktree(&self, repo: &Path, path: &Path, commit_ish: &str) -> bool {
        let Some(path_str) = path.to_str() else {
            return false;
        };

        self.run_ok(repo, &["worktree", "add", "--detach", path_str, commit_ish])
    }

    fn remove_worktree(&self, repo: &Path, path: &Path, force: bool) -> bool {
        let Some(path_str) = path.to_str() else {
            return false;
        };
        let mut args = vec!["worktree", "remove"];

        if force {
            args.push("--force");
        }
        args.push(path_str);

        self.run_ok(repo, &args)
    }

    fn commit(&self, wt: &Path, message: &str) -> bool {
        self.run_ok(wt, &["commit", "--quiet", "-m", message])
    }

    fn push(&self, wt: &Path, branch: &str) -> bool {
        exec(
            Some(wt),
            &["push", "--quiet", "origin", branch],
            FETCH_TIMEOUT,
        )
        .is_some_and(|output| output.ok)
    }
}
