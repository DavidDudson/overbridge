//! Workspace diffs (`git diff HEAD` per repo worktree) and hunk actions (one `git apply` of a one-hunk patch).
//!
//! Frontends and agents share the tree, so obd runs a worktree's actions one after another: two frontends that send
//! the same hunk get one effect and one refusal from git.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ob_proto::gui::{DiffNotes, FileIndex, Risk};
use serde::{Deserialize, Serialize};

use crate::error::Failure;
use crate::index::{self, Side};
use crate::runner::Git;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PatchKind {
    /// Adds the working-tree hunk to the index.
    Stage,
    /// Takes the staged hunk out of the index.
    Unstage,
    /// Undoes the working-tree hunk in the files.
    Revert,
}

impl PatchKind {
    /// The patch goes on stdin.
    #[must_use]
    pub const fn git_args(self) -> &'static [&'static str] {
        match self {
            Self::Stage => &["apply", "--cached", "--recount", "-"],
            Self::Unstage => &["apply", "--cached", "--reverse", "--recount", "-"],
            Self::Revert => &["apply", "--reverse", "--recount", "-"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchArgs {
    pub ws: String,
    /// The repo folder inside the workspace.
    pub repo: String,
    pub action: PatchKind,
    /// One hunk, as `git apply` takes it.
    pub patch: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// The merge base with the default branch against the worktree; `HEAD` when there is none.
    Branch,
    /// `HEAD` against the worktree.
    #[default]
    Uncommitted,
    /// The merge base against `HEAD`, commits alone; empty when there is no merge base.
    Committed,
    /// Its trees come from the turn record, so it is read with [`DiffHost::between`].
    Turn,
}

impl Scope {
    const ALL: [Self; 4] = [Self::Branch, Self::Uncommitted, Self::Committed, Self::Turn];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Uncommitted => "uncommitted",
            Self::Committed => "committed",
            Self::Turn => "turn",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.word() == word)
    }

    /// Only a diff that starts at `HEAD` patches the index or the worktree.
    #[must_use]
    pub const fn patchable(self) -> bool {
        matches!(self, Self::Uncommitted)
    }
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct RepoDiff {
    /// Relative to the workspace.
    pub repo: String,
    pub diff: String,
    /// Absent when the diff starts at `HEAD` and when no base was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Absent when the noise analysis failed; everything is then shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<DiffNotes>,
    /// The files with staged changes; absent outside the uncommitted scope and when git could not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<Vec<FileIndex>>,
    /// `diff` is then empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `GET /view/diff/<ws>`.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct DiffView {
    /// In name order.
    pub repos: Vec<RepoDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnSpan>,
    /// Why there is nothing to show, when an empty diff would not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<Risk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<Edits>,
}

#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct Edits {
    pub seq: u64,
    pub latest: Option<EditedFile>,
    pub recent: Vec<EditedFile>,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct EditedFile {
    pub repo: String,
    pub path: String,
}

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug, Clone, Copy))]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    ChangeRequested,
    Nit,
    Future,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct HeldMark {
    /// Empty when the workspace holds no repo that matches the reviewed PR.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    /// Relative to the repo.
    pub file: String,
    /// In the new file.
    pub line: usize,
    pub severity: Tier,
    /// Whether the review sends it.
    pub keep: bool,
    /// The checkout left the commit the finding was prepared for, so `line` may point elsewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub summary: String,
}

type HeldReader = Box<dyn Fn(&str) -> Vec<HeldMark> + Send + Sync>;
type RiskReader = Box<dyn Fn(&str) -> Vec<Risk> + Send + Sync>;

/// Turns are named by when they began (ms).
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct TurnSpan {
    pub at: u64,
    /// The newest turn; a read that names no turn shows it.
    pub latest: bool,
    /// Local time of day, `HH:MM`.
    pub clock: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoTrees {
    pub repo: String,
    pub base: String,
    pub against: String,
}

#[derive(Debug)]
struct Watch {
    last_read: Instant,
    seen: Option<u64>,
    /// Kept so the poll compares with the same PR base as the last read.
    base: Option<String>,
}

type ContextLines = Box<dyn Fn(&Path) -> u32 + Send + Sync>;

/// git's own default, which a diff never goes below.
const GIT_CONTEXT: u32 = 3;

pub struct DiffHost<G: Git> {
    root: PathBuf,
    git: G,
    max_patch: usize,
    context: ContextLines,
    locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    watched: Mutex<HashMap<(String, Scope), Watch>>,
    held: HeldReader,
    risks: RiskReader,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps the index's mtime: git re-reads files written since, and a newer mtime would hide an edit that kept its size.
/// A repo with no index yet starts from an empty one.
fn copy_index(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.exists() {
        return Ok(());
    }
    let written = std::fs::metadata(from)?.modified()?;
    std::fs::copy(from, to)?;
    std::fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(written)
}

fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

fn inseparable(_: index::Inseparable) -> Failure {
    Failure::new("a nearby staged or unstaged change cannot be separated from this hunk")
}

fn fingerprint(view: &DiffView) -> u64 {
    let mut hasher = DefaultHasher::new();
    for repo in &view.repos {
        repo.repo.hash(&mut hasher);
        repo.diff.hash(&mut hasher);
        repo.index.hash(&mut hasher);
        repo.error.hash(&mut hasher);
    }
    view.held.hash(&mut hasher);
    view.risks.hash(&mut hasher);
    hasher.finish()
}

impl<G: Git> std::fmt::Debug for DiffHost<G> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("DiffHost")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl<G: Git> DiffHost<G> {
    /// A patch larger than `max_patch` bytes is refused.
    #[must_use]
    pub fn new(root: PathBuf, git: G, max_patch: usize) -> Self {
        Self {
            root,
            git,
            max_patch,
            context: Box::new(|_dir| GIT_CONTEXT),
            locks: Mutex::new(HashMap::new()),
            watched: Mutex::new(HashMap::new()),
            held: Box::new(|_| Vec::new()),
            risks: Box::new(|_| Vec::new()),
        }
    }

    /// Never fewer lines of context than git's own.
    #[must_use]
    pub fn with_context(mut self, context: impl Fn(&Path) -> u32 + Send + Sync + 'static) -> Self {
        self.context = Box::new(context);
        self
    }

    /// A change to the held findings moves the diff.
    #[must_use]
    pub fn with_held(
        mut self,
        held: impl Fn(&str) -> Vec<HeldMark> + Send + Sync + 'static,
    ) -> Self {
        self.held = Box::new(held);
        self
    }

    #[must_use]
    pub fn with_risks(mut self, risks: impl Fn(&str) -> Vec<Risk> + Send + Sync + 'static) -> Self {
        self.risks = Box::new(risks);
        self
    }

    /// A folder is a repo when it has a `.git` entry. Sorted by name.
    fn repos(&self, ws: &str) -> Result<Vec<(String, PathBuf)>, Failure> {
        if !plain(ws) {
            return Err(Failure::new(format!("{ws:?} is not a workspace name")));
        }
        let folder = self.root.join(ws);
        let entries = std::fs::read_dir(&folder)
            .map_err(|error| Failure::new(format!("{}: {error}", folder.display())))?;
        let mut repos: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.join(".git").exists())
            .filter_map(|path| {
                let name = path.file_name()?.to_str()?.to_owned();
                Some((name, path))
            })
            .collect();
        repos.sort();
        Ok(repos)
    }

    fn read(&self, ws: &str, scope: Scope, pr_base: Option<&str>) -> Result<DiffView, Failure> {
        let view = self.compare(ws, scope, pr_base)?;
        Ok(DiffView {
            held: (self.held)(ws),
            risks: (self.risks)(ws),
            ..view
        })
    }

    fn compare(&self, ws: &str, scope: Scope, pr_base: Option<&str>) -> Result<DiffView, Failure> {
        let mut repos = Vec::new();
        if scope == Scope::Turn {
            return Err(Failure::new("a turn is read from its trees"));
        }
        for (name, dir) in self.repos(ws)? {
            let found = match scope {
                Scope::Uncommitted | Scope::Turn => None,
                Scope::Branch | Scope::Committed => self.merge_base(&dir, &name, pr_base),
            };
            let (base, sha) = found.unzip();
            let revs = match (scope, sha.as_deref()) {
                (Scope::Committed, Some(sha)) => vec![sha, "HEAD"],
                (Scope::Committed, None) => {
                    repos.push(RepoDiff {
                        repo: name,
                        diff: String::new(),
                        base: None,
                        notes: None,
                        index: None,
                        error: None,
                    });
                    continue;
                }
                (Scope::Branch | Scope::Uncommitted | Scope::Turn, sha) => {
                    vec![sha.unwrap_or("HEAD")]
                }
            };
            // One rev compares with the worktree, where a new file may not be added yet.
            let read = match revs.as_slice() {
                // A file that vanishes or cannot be read must not take the tracked changes with it.
                [rev] => self
                    .worktree_diff(&dir, rev)
                    .or_else(|_| self.diff_of(&dir, None, &[rev])),
                _ => self.diff_of(&dir, None, &revs),
            };
            let (diff, error) = match read {
                Ok(diff) => (diff, None),
                Err(failure) => (String::new(), Some(failure.to_string())),
            };
            let index = (scope == Scope::Uncommitted && !diff.is_empty())
                .then(|| self.index_of(&dir))
                .flatten();
            repos.push(RepoDiff {
                repo: name,
                diff,
                base,
                notes: None,
                index,
                error,
            });
        }
        Ok(DiffView {
            repos,
            ..DiffView::default()
        })
    }

    /// A repo the workspace does not hold, and a tree that is no object id, are left out.
    ///
    /// # Errors
    /// The workspace name is not plain or its folder cannot be read. A repo git cannot compare (a pruned tree, say) says
    /// why in its own `error`.
    pub fn between(&self, ws: &str, trees: &[RepoTrees]) -> Result<Vec<RepoDiff>, Failure> {
        let object = |id: &str| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit());
        let dirs = self.repos(ws)?;
        let mut repos = Vec::new();
        for pair in trees {
            let Some((name, dir)) = dirs.iter().find(|(name, _)| *name == pair.repo) else {
                continue;
            };
            if !object(&pair.base) || !object(&pair.against) {
                continue;
            }
            let (diff, error) = match self.diff_of(dir, None, &[&pair.base, &pair.against]) {
                Ok(diff) => (diff, None),
                Err(failure) => (String::new(), Some(failure.to_string())),
            };
            repos.push(RepoDiff {
                repo: name.clone(),
                diff,
                base: None,
                notes: None,
                index: None,
                error,
            });
        }
        Ok(repos)
    }

    /// `rev` against the worktree, untracked files included. They are marked intent-to-add in a copy of the index, which
    /// stores no file content and leaves the repo's own index alone.
    fn worktree_diff(&self, dir: &Path, rev: &str) -> Result<String, Failure> {
        let listed = self.git.run(
            dir,
            &["ls-files", "-z", "--others", "--exclude-standard"],
            "",
        )?;
        if listed.is_empty() {
            return self.diff_of(dir, None, &[rev]);
        }
        let removed = self.git.run(
            dir,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "--diff-filter=D",
                "-z",
            ],
            "",
        )?;
        let removed: HashSet<&str> = removed.split_terminator('\0').collect();
        // A trailing `/` is a repo inside this one, which has no lines to show. A file removed from the index only
        // would compare as unchanged once marked, hiding the removal.
        let untracked: String = listed
            .split_terminator('\0')
            .filter(|path| !path.ends_with('/') && !removed.contains(path))
            .flat_map(|path| [path, "\0"])
            .collect();
        if untracked.is_empty() {
            return self.diff_of(dir, None, &[rev]);
        }

        let own = self.git.run(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            "",
        )?;
        let folder = tempfile::tempdir()?;
        let index = folder.path().join("index");
        copy_index(Path::new(own.trim_end_matches('\n')), &index)?;
        self.git.run_indexed(
            dir,
            &index,
            &[
                "--literal-pathspecs",
                "add",
                "--intent-to-add",
                "--sparse",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ],
            &untracked,
        )?;
        self.diff_of(dir, Some(&index), &[rev])
    }

    /// Whether `hunk` adds a file the index does not hold, so reversing it would delete the only copy.
    fn deletes_untracked(&self, dir: &Path, hunk: &str) -> Result<bool, Failure> {
        let adds = hunk
            .lines()
            .take_while(|line| !line.starts_with("@@"))
            .any(|line| line.starts_with("new file mode "));
        if !adds {
            return Ok(false);
        }
        // git names the path itself, since a header may quote it.
        let counted = self
            .git
            .run(dir, &["apply", "--numstat", "-z", "-"], hunk)?;
        let Some(path) = counted
            .split_terminator('\0')
            .find_map(|entry| entry.splitn(3, '\t').nth(2))
        else {
            return Ok(true);
        };
        self.git
            .run(dir, &["--literal-pathspecs", "ls-files", "--", path], "")
            .map(|listed| listed.is_empty())
    }

    /// Overrides every user setting that changes a path or the text, so the diff parses.
    fn diff_of(&self, dir: &Path, index: Option<&Path>, revs: &[&str]) -> Result<String, Failure> {
        let unified = format!("--unified={}", (self.context)(dir).max(GIT_CONTEXT));
        let args: Vec<&str> = std::iter::once(unified.as_str())
            .chain(revs.iter().copied())
            .collect();
        self.raw_diff(dir, index, &args)
    }

    fn raw_diff(&self, dir: &Path, index: Option<&Path>, rest: &[&str]) -> Result<String, Failure> {
        let mut args = vec![
            "-c",
            "core.quotepath=off",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--submodule=short",
        ];
        args.extend_from_slice(rest);
        index.map_or_else(
            || self.git.run(dir, &args, ""),
            |index| self.git.run_indexed(dir, index, &args, ""),
        )
    }

    /// The `repos.toml` default branch, else the one the bare repository has checked out.
    fn configured_branch(&self, repo: &str) -> Option<String> {
        let named = std::fs::read_to_string(self.root.join("repos.toml"))
            .ok()
            .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
            .and_then(|data| {
                let branch = data.get("repos")?.get(repo)?.get("default_branch")?;
                branch.as_str().map(str::to_owned)
            })
            .filter(|branch| !branch.is_empty());
        named.or_else(|| {
            let bare = self.root.join(".bare").join(format!("{repo}.git"));
            self.git
                .run(&bare, &["symbolic-ref", "--short", "HEAD"], "")
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|branch| !branch.is_empty())
        })
    }

    /// `origin/<pr_base>`, else the default branch: the configured one, else the remote's, else `origin/main` or `origin/master`.
    fn merge_base(
        &self,
        dir: &Path,
        repo: &str,
        pr_base: Option<&str>,
    ) -> Option<(String, String)> {
        // The full ref name keeps a PR base from reading as a git flag.
        let listed = pr_base.map(|base| {
            (
                format!("origin/{base}"),
                format!("refs/remotes/origin/{base}"),
            )
        });
        let configured = self
            .configured_branch(repo)
            .map(|branch| format!("origin/{branch}"));
        let defaults = configured
            .into_iter()
            .chain(["origin/HEAD", "origin/main", "origin/master"].map(str::to_owned))
            .map(|name| (name.clone(), name));
        listed.into_iter().chain(defaults).find_map(|(name, rev)| {
            let sha = self
                .git
                .run(dir, &["merge-base", "HEAD", &rev], "")
                .ok()?
                .trim()
                .to_owned();

            (!sha.is_empty()).then_some((name, sha))
        })
    }

    /// Reading a worktree diff puts it on the watch list until its time runs out.
    ///
    /// # Errors
    /// The workspace name is not plain, its folder cannot be read, or git failed.
    pub fn view(&self, ws: &str, scope: Scope, now: Instant) -> Result<DiffView, Failure> {
        self.view_against(ws, scope, None, now)
    }

    /// [`Self::view`], with a branch scope compared with `origin/<pr_base>` where the repo has it.
    ///
    /// # Errors
    /// As [`Self::view`].
    pub fn view_against(
        &self,
        ws: &str,
        scope: Scope,
        pr_base: Option<&str>,
        now: Instant,
    ) -> Result<DiffView, Failure> {
        let view = self.read(ws, scope, pr_base)?;
        let base = pr_base.map(str::to_owned);
        if scope == Scope::Committed {
            return Ok(view);
        }
        let print = fingerprint(&view);
        locked(&self.watched)
            .entry((ws.to_owned(), scope))
            .and_modify(|watch| {
                watch.last_read = now;
                watch.base.clone_from(&base);
            })
            .or_insert(Watch {
                last_read: now,
                seen: Some(print),
                base,
            });
        Ok(view)
    }

    /// Runs after every earlier action on the same worktree. The patch must still match the files. Of the index, only
    /// what lies within the hunk moves, so a partly staged one can be staged, unstaged or reverted.
    ///
    /// # Errors
    /// A name that leaves its folder, a repo that is not a worktree, a patch past the size limit, or git's refusal.
    pub fn patch(&self, args: &PatchArgs) -> Result<(), Failure> {
        if args.patch.len() > self.max_patch {
            return Err(Failure::new(format!(
                "the patch is larger than {} bytes",
                self.max_patch
            )));
        }
        if !plain(&args.repo) {
            return Err(Failure::new(format!("{:?} is not a repo name", args.repo)));
        }
        let (_, dir) = self
            .repos(&args.ws)?
            .into_iter()
            .find(|(name, _)| *name == args.repo)
            .ok_or_else(|| Failure::new(format!("{} is not a repo of {}", args.repo, args.ws)))?;
        let lock = Arc::clone(locked(&self.locks).entry(dir.clone()).or_default());
        let _turn = locked(&lock);
        let apply = |flags: &[&str], patch: &str| {
            let base = ["apply", "--recount"];
            let line: Vec<&str> = base.iter().chain(flags).chain(&["-"]).copied().collect();
            self.git.run(&dir, &line, patch).map(drop)
        };
        let restore = |part: &str, failure: Failure| match apply(&["--cached"], part) {
            Ok(()) => Err(failure),
            Err(again) => Err(Failure::new(format!(
                "{failure}; the index was not restored: {again}"
            ))),
        };
        apply(&["--reverse", "--check"], &args.patch)?;
        if self.deletes_untracked(&dir, &args.patch)? {
            return match args.action {
                PatchKind::Stage => apply(&["--cached"], &args.patch),
                PatchKind::Unstage => Err(Failure::new("nothing in this hunk is staged")),
                PatchKind::Revert => Err(Failure::new(
                    "git has no copy of this untracked file, so reverting would lose it; delete it yourself",
                )),
            };
        }
        let path = index::patch_path(&args.patch)
            .ok_or_else(|| Failure::new("the patch names no file"))?;
        let literal = format!(":(literal){path}");
        match args.action {
            PatchKind::Stage => {
                let part = self.raw_diff(&dir, None, &["--unified=3", "--", &literal])?;
                let part = index::within(&part, &args.patch, Side::New)
                    .map_err(inseparable)?
                    .ok_or_else(|| Failure::new("this hunk is already staged"))?;
                apply(&["--cached"], &part)
            }
            PatchKind::Unstage => {
                let part = self.staged_part(&dir, &literal, &args.patch)?;
                let part = part.ok_or_else(|| Failure::new("nothing in this hunk is staged"))?;
                apply(&["--cached", "--reverse"], &part)
            }
            PatchKind::Revert => {
                let part = self.staged_part(&dir, &literal, &args.patch)?;
                if let Some(part) = &part {
                    apply(&["--cached", "--reverse"], part)?;
                }
                apply(&["--reverse"], &args.patch).or_else(|failure| match &part {
                    Some(part) => restore(part, failure),
                    None => Err(failure),
                })
            }
        }
    }

    /// The staged hunks of one file within `patch`, as a patch.
    fn staged_part(&self, dir: &Path, file: &str, patch: &str) -> Result<Option<String>, Failure> {
        let part = self.raw_diff(dir, None, &["--cached", "--unified=3", "--", file])?;
        index::within(&part, patch, Side::Old).map_err(inseparable)
    }

    /// The files of `dir` with staged changes; `None` when git could not say.
    fn index_of(&self, dir: &Path) -> Option<Vec<FileIndex>> {
        let staged = self
            .raw_diff(dir, None, &["--cached", "--unified=0"])
            .ok()?;
        if staged.is_empty() {
            return Some(Vec::new());
        }
        let unstaged = self.raw_diff(dir, None, &["--unified=0"]).ok()?;
        Some(index::files_of(&staged, &unstaged))
    }

    /// Each moved workspace once; a diff not read for `ttl` is dropped from the list.
    pub fn changed(&self, now: Instant, ttl: Duration) -> Vec<String> {
        let mut moved = Vec::new();
        for key in self.expire(now, ttl) {
            let pr_base = locked(&self.watched)
                .get(&key)
                .and_then(|watch| watch.base.clone());
            let Ok(view) = self.read(&key.0, key.1, pr_base.as_deref()) else {
                continue;
            };
            let print = fingerprint(&view);
            if self.note_seen(&key, print) {
                moved.push(key.0);
            }
        }
        moved.dedup();
        moved
    }

    fn expire(&self, now: Instant, ttl: Duration) -> Vec<(String, Scope)> {
        let mut watched = locked(&self.watched);
        watched.retain(|_, watch| now.saturating_duration_since(watch.last_read) < ttl);
        let mut keys: Vec<(String, Scope)> = watched.keys().cloned().collect();
        drop(watched);
        keys.sort();
        keys
    }

    fn note_seen(&self, key: &(String, Scope), print: u64) -> bool {
        let mut watched = locked(&self.watched);
        let Some(watch) = watched.get_mut(key) else {
            return false;
        };
        let moved = watch.seen != Some(print);
        watch.seen = Some(print);
        drop(watched);
        moved
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::HunkIndex;
    use crate::runner::SystemGit;

    const LIMIT: Duration = Duration::from_secs(10);

    #[test]
    fn a_diff_view_survives_rkyv_and_a_cut_reply_is_rejected() {
        let view = DiffView {
            repos: vec![RepoDiff {
                repo: "r".to_owned(),
                diff: "@@ -1 +1 @@\n-a\n+b\n".to_owned(),
                base: Some("origin/main".to_owned()),
                notes: None,
                index: Some(vec![FileIndex {
                    path: "a.rs".to_owned(),
                    staged: vec![ob_proto::gui::Span { start: 1, len: 1 }],
                    unstaged: Vec::new(),
                }]),
                error: None,
            }],
            held: vec![HeldMark {
                repo: "r".to_owned(),
                file: "a.rs".to_owned(),
                line: 3,
                severity: Tier::Nit,
                keep: true,
                stale: false,
                summary: "s".to_owned(),
            }],
            ..DiffView::default()
        };
        let bytes = ob_proto::wire::encode(&view).expect("encodes");
        let cut = bytes.get(..bytes.len() - 1).expect("bytes");

        assert_eq!(
            ob_proto::wire::decode::<DiffView>(&bytes).expect("decodes"),
            view
        );
        let _refused = ob_proto::wire::decode::<DiffView>(cut).unwrap_err();
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        SystemGit::new(LIMIT).run(dir, args, "").unwrap_or_default()
    }

    /// A workspace `w` with one repo `r` holding `a.txt` committed as `one\ntwo\n` and edited to `one\nthree\n`.
    fn fixture() -> (tempfile::TempDir, DiffHost<SystemGit>, PathBuf) {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        std::fs::create_dir_all(&repo).expect("repo dir");
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "t"],
        ] {
            git(&repo, args);
        }
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").expect("write");
        git(&repo, &["add", "a.txt"]);
        git(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "first"],
        );
        std::fs::write(repo.join("a.txt"), "one\nthree\n").expect("edit");
        let host = DiffHost::new(root.path().to_path_buf(), SystemGit::new(LIMIT), 1 << 20);
        (root, host, repo)
    }

    const HUNK: &str = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n";

    fn stage(ws: &str, repo: &str) -> PatchArgs {
        PatchArgs {
            ws: ws.to_owned(),
            repo: repo.to_owned(),
            action: PatchKind::Stage,
            patch: HUNK.to_owned(),
        }
    }

    #[test]
    fn notes_from_a_daemon_that_sends_no_context_take_the_default() {
        let view: DiffView = serde_json::from_str(
            r#"{"repos":[{"repo":"r","diff":"","notes":{"files":[],"counts":{"files":0,"filesToRead":0,"lines":0,"linesToRead":0,"hidden":[]}}}]}"#,
        )
        .expect("parses");

        let notes = view.repos.first().and_then(|repo| repo.notes.as_ref());

        assert_eq!(
            notes.map(|notes| (notes.context, notes.relaxed_context)),
            Some((1, 3))
        );
    }

    #[test]
    fn a_reply_from_a_daemon_that_sends_no_notes_still_parses() {
        let view: DiffView =
            serde_json::from_str(r#"{"repos":[{"repo":"r","diff":""}]}"#).expect("parses");

        assert_eq!(
            view.repos.first().map(|repo| repo.notes.is_none()),
            Some(true)
        );
    }

    #[test]
    fn the_view_holds_the_diff_of_each_repo_and_a_staged_hunk_leaves_it_in_the_index() {
        let (_root, host, repo) = fixture();
        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");
        assert_eq!(
            view.repos
                .iter()
                .map(|part| (part.repo.as_str(), part.diff.contains("+three")))
                .collect::<Vec<_>>(),
            [("r", true)]
        );
        assert_eq!(host.patch(&stage("w", "r")), Ok(()));
        assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "a.txt\n");
        let undone = PatchArgs {
            action: PatchKind::Unstage,
            ..stage("w", "r")
        };
        assert_eq!(host.patch(&undone), Ok(()));
        assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "");
        let revert = PatchArgs {
            action: PatchKind::Revert,
            ..stage("w", "r")
        };
        assert_eq!(host.patch(&revert), Ok(()));
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap_or_default(),
            "one\ntwo\n"
        );
    }

    /// `a.txt` with line 2 staged as `staged`, then left as `now`; `HUNK`-shaped for the worktree.
    fn hunk_of(host: &DiffHost<SystemGit>, repo: &Path, staged: &str, now: &str) -> String {
        std::fs::write(repo.join("a.txt"), staged).expect("write");
        git(repo, &["add", "a.txt"]);
        std::fs::write(repo.join("a.txt"), now).expect("write");
        host.view("w", Scope::Uncommitted, Instant::now())
            .expect("view")
            .repos
            .remove(0)
            .diff
    }

    /// The text of the index and of the worktree after `action`.
    #[rstest]
    #[case::revert_of_a_staged_hunk(PatchKind::Revert, "one\nthree\n", "one\ntwo\n", "one\ntwo\n")]
    #[case::revert_of_a_partly_staged_hunk(
        PatchKind::Revert,
        "one\nfour\n",
        "one\ntwo\n",
        "one\ntwo\n"
    )]
    #[case::stage_of_the_rest(PatchKind::Stage, "one\nfour\n", "one\nthree\n", "one\nthree\n")]
    #[case::unstage_of_the_staged_part(
        PatchKind::Unstage,
        "one\nfour\n",
        "one\ntwo\n",
        "one\nthree\n"
    )]
    fn a_hunk_the_index_holds_in_part_or_whole_takes_each_action(
        #[case] action: PatchKind,
        #[case] staged: &str,
        #[case] index: &str,
        #[case] worktree: &str,
    ) {
        let (_root, host, repo) = fixture();
        let patch = hunk_of(&host, &repo, staged, "one\nthree\n");

        assert_eq!(
            host.patch(&PatchArgs {
                action,
                patch,
                ..stage("w", "r")
            }),
            Ok(())
        );

        assert_eq!(
            (
                git(&repo, &["show", ":a.txt"]),
                std::fs::read_to_string(repo.join("a.txt")).unwrap_or_default(),
            ),
            (index.to_owned(), worktree.to_owned())
        );
    }

    #[rstest]
    #[case::stage_when_staged(PatchKind::Stage, "one\nthree\n", "this hunk is already staged")]
    #[case::unstage_when_not(PatchKind::Unstage, "one\ntwo\n", "nothing in this hunk is staged")]
    fn an_action_that_cannot_apply_says_why(
        #[case] action: PatchKind,
        #[case] staged: &str,
        #[case] why: &str,
    ) {
        let (_root, host, repo) = fixture();
        let patch = hunk_of(&host, &repo, staged, "one\nthree\n");

        assert_eq!(
            host.patch(&PatchArgs {
                action,
                patch,
                ..stage("w", "r")
            }),
            Err(Failure::new(why))
        );
    }

    #[test]
    fn a_git_add_moves_the_watch_and_the_view_names_what_is_staged() {
        let (_root, host, repo) = fixture();
        let start = Instant::now();
        let ttl = Duration::from_secs(60);
        host.view("w", Scope::Uncommitted, start).expect("view");

        git(&repo, &["add", "a.txt"]);

        assert_eq!(host.changed(start, ttl), ["w"]);
        let view = host.view("w", Scope::Uncommitted, start).expect("view");
        let files = view.repos.first().and_then(|repo| repo.index.as_deref());
        assert_eq!(
            files.map(|files| HunkIndex::of(
                files,
                "a.txt",
                "@@ -1,2 +1,2 @@\n one\n-two\n+three\n"
            )),
            Some(HunkIndex::Staged)
        );
    }

    #[rstest]
    #[case::below_git_s_own(1, "@@ -3,7 +3,7 @@")]
    #[case::above_it(5, "@@ -1,11 +1,11 @@")]
    fn a_diff_holds_the_context_its_repo_asks_for(#[case] context: u32, #[case] header: &str) {
        let (_root, host, repo) = fixture();
        let host = host.with_context(move |_dir| context);
        commit(&repo, "n.txt", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\n");
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").expect("undo");
        std::fs::write(repo.join("n.txt"), "a\nb\nc\nd\ne\nF\ng\nh\ni\nj\nk\n").expect("edit");

        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");

        assert_eq!(
            view.repos.first().map(|part| part.diff.contains(header)),
            Some(true)
        );
    }

    #[test]
    fn the_view_names_files_the_same_under_any_git_settings() {
        let (_root, host, repo) = fixture();
        git(&repo, &["config", "diff.noprefix", "true"]);
        std::fs::write(repo.join("café.txt"), "new\n").expect("file");
        git(&repo, &["add", "café.txt"]);
        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");

        assert_eq!(
            view.repos
                .first()
                .map(|repo| repo.diff.contains("+++ b/café.txt\n")),
            Some(true)
        );
    }

    #[rstest]
    #[case(Scope::Uncommitted)]
    #[case(Scope::Branch)]
    fn an_untracked_file_shows_and_the_index_is_left_alone(#[case] scope: Scope) {
        let (_root, host, repo) = fixture();
        std::fs::write(repo.join(".gitignore"), "skip.txt\n").expect("ignore");
        std::fs::write(repo.join("skip.txt"), "ignored\n").expect("file");
        std::fs::write(repo.join("new file.txt"), "fresh\n").expect("file");
        git(&repo, &["init", "-q", "nested"]);
        let before = git(&repo, &["status", "--porcelain"]);

        let view = host.view("w", scope, Instant::now()).expect("view");

        let diff = first_diff(&view);
        assert_eq!(
            ["+fresh\n", "+three\n", "+ignored\n"].map(|line| diff.contains(line)),
            [true, true, false]
        );
        assert_eq!(git(&repo, &["status", "--porcelain"]), before);
    }

    #[test]
    fn an_untracked_file_stages_and_is_not_reverted_until_git_holds_it() {
        let (_root, host, repo) = fixture();
        std::fs::write(repo.join("new file.txt"), "fresh\n").expect("file");
        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");
        let diff = first_diff(&view);
        let added = diff
            .find("diff --git a/new file.txt")
            .and_then(|at| diff.get(at..))
            .unwrap_or_default()
            .to_owned();
        let send = |action| {
            host.patch(&PatchArgs {
                action,
                patch: added.clone(),
                ..stage("w", "r")
            })
        };

        assert!(send(PatchKind::Revert).is_err());
        assert!(repo.join("new file.txt").exists());
        assert_eq!(send(PatchKind::Stage), Ok(()));
        assert_eq!(git(&repo, &["show", ":new file.txt"]), "fresh\n");
        assert_eq!(send(PatchKind::Revert), Ok(()));
        assert!(!repo.join("new file.txt").exists());
    }

    fn first_diff(view: &DiffView) -> &str {
        view.repos.first().map_or("", |part| part.diff.as_str())
    }

    #[test]
    fn an_unreadable_untracked_file_leaves_the_tracked_changes() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_root, host, repo) = fixture();
        std::fs::write(repo.join("secret"), "x\n").expect("file");
        std::fs::set_permissions(repo.join("secret"), std::fs::Permissions::from_mode(0o000))
            .expect("chmod");

        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");

        assert!(first_diff(&view).contains("+three\n"));
    }

    #[test]
    fn a_file_removed_from_the_index_only_still_shows_as_removed() {
        let (_root, host, repo) = fixture();
        git(&repo, &["rm", "-q", "--cached", "-f", "a.txt"]);

        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");

        assert!(first_diff(&view).contains("deleted file mode"));
    }

    #[test]
    fn a_revert_the_worktree_refuses_leaves_the_index_as_it_was() {
        use std::os::unix::fs::PermissionsExt as _;

        let (_root, host, repo) = fixture();
        let folder = repo.join("d");
        let file = folder.join("f");
        let mode = |bits| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(bits));
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(&file, "one\n").expect("file");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "d"]);
        std::fs::write(&file, "two\n").expect("file");
        git(&repo, &["add", "."]);
        std::fs::write(&file, "three\n").expect("file");
        let revert = PatchArgs {
            action: PatchKind::Revert,
            patch: git(&repo, &["diff", "HEAD", "--", "d/f"]),
            ..stage("w", "r")
        };

        mode(0o555).expect("read only");
        let reverted = host.patch(&revert);
        mode(0o755).expect("writable");

        assert!(reverted.is_err());
        assert_eq!(git(&repo, &["show", ":d/f"]), "two\n");
    }

    #[test]
    fn a_hunk_of_an_untracked_file_is_staged() {
        let (_root, host, repo) = fixture();
        std::fs::write(repo.join("new.txt"), "fresh\n").expect("file");
        let view = host.view("w", Scope::Uncommitted, Instant::now());
        let diff = view.expect("view").repos.remove(0).diff;
        let patch = diff
            .find("diff --git a/new.txt")
            .and_then(|at| diff.get(at..))
            .expect("new file")
            .to_owned();

        assert_eq!(
            host.patch(&PatchArgs {
                patch,
                ..stage("w", "r")
            }),
            Ok(())
        );
        assert_eq!(git(&repo, &["show", ":new.txt"]), "fresh\n");
    }

    #[test]
    fn a_staged_new_file_with_a_quoted_name_is_reverted() {
        let (_root, host, repo) = fixture();
        std::fs::write(repo.join("say \"hi\".txt"), "fresh\n").expect("file");
        git(&repo, &["add", "."]);
        let patch = git(&repo, &["diff", "--cached", "--", "say \"hi\".txt"]);

        let revert = PatchArgs {
            action: PatchKind::Revert,
            patch,
            ..stage("w", "r")
        };

        assert_eq!(host.patch(&revert), Ok(()));
        assert!(!repo.join("say \"hi\".txt").exists());
    }

    /// (committed line shown, loose line shown) for each scope.
    fn shown(host: &DiffHost<SystemGit>, scope: Scope) -> Vec<(bool, bool)> {
        host.view("w", scope, Instant::now())
            .expect("view")
            .repos
            .iter()
            .map(|part| {
                (
                    part.diff.contains("+committed"),
                    part.diff.contains("+loose"),
                )
            })
            .collect()
    }

    fn commit(repo: &Path, name: &str, text: &str) {
        std::fs::write(repo.join(name), text).expect("write");
        git(repo, &["add", name]);
        git(
            repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", name],
        );
    }

    /// One commit past `origin/<default>`, with one file staged and not committed.
    fn branched(default: &str) -> (tempfile::TempDir, DiffHost<SystemGit>) {
        let (root, host, repo) = fixture();
        git(&repo, &["checkout", "-q", "--", "a.txt"]);
        let remote = format!("refs/remotes/origin/{default}");
        git(&repo, &["update-ref", &remote, "HEAD"]);
        git(&repo, &["checkout", "-q", "-b", "feature"]);
        commit(&repo, "b.txt", "committed\n");
        std::fs::write(repo.join("c.txt"), "loose\n").expect("write");
        git(&repo, &["add", "c.txt"]);
        (root, host)
    }

    #[rstest]
    #[case(Scope::Branch, (true, true))]
    #[case(Scope::Uncommitted, (false, true))]
    #[case(Scope::Committed, (true, false))]
    fn each_scope_shows_its_part_of_the_branch(#[case] scope: Scope, #[case] want: (bool, bool)) {
        let (_root, host) = branched("main");

        assert_eq!(shown(&host, scope), [want]);
    }

    #[test]
    fn the_default_branch_of_repos_toml_is_the_base() {
        let (root, host) = branched("trunk");
        std::fs::write(
            root.path().join("repos.toml"),
            "[repos.r]\ndefault_branch = \"trunk\"\n",
        )
        .expect("write");

        assert_eq!(shown(&host, Scope::Branch), [(true, true)]);
    }

    #[rstest]
    #[case(Scope::Branch, true)]
    #[case(Scope::Committed, false)]
    fn with_no_merge_base_the_branch_is_the_edits_and_nothing_is_committed(
        #[case] scope: Scope,
        #[case] edits: bool,
    ) {
        let (_root, host, _repo) = fixture();

        let view = host.view("w", scope, Instant::now()).expect("view");

        assert_eq!(
            view.repos
                .iter()
                .map(|part| part.diff.contains("+three"))
                .collect::<Vec<_>>(),
            [edits]
        );
    }

    #[test]
    fn two_frontends_sending_one_hunk_get_one_effect_and_one_refusal() {
        let (_root, host, repo) = fixture();
        let host = Arc::new(host);
        let gate = Arc::new(Barrier::new(2));
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let (host, gate) = (Arc::clone(&host), Arc::clone(&gate));
                std::thread::spawn(move || {
                    gate.wait();
                    host.patch(&stage("w", "r"))
                })
            })
            .collect();
        let mut done = 0;
        for worker in workers {
            if worker.join().is_ok_and(|result| result.is_ok()) {
                done += 1;
            }
        }
        assert_eq!(
            (done, git(&repo, &["diff", "--cached", "--name-only"])),
            (1, "a.txt\n".to_owned())
        );
    }

    #[test]
    fn names_that_leave_the_folder_and_oversized_patches_are_refused() {
        let (_root, host, _repo) = fixture();
        assert_eq!(
            [
                host.patch(&stage("..", "r")).is_err(),
                host.patch(&stage("w", "../r")).is_err(),
                host.patch(&stage("w", "missing")).is_err(),
                host.view("a/b", Scope::Uncommitted, Instant::now())
                    .is_err(),
            ],
            [true; 4]
        );
        let small = DiffHost::new(host.root().to_path_buf(), SystemGit::new(LIMIT), 8);
        assert_eq!(
            small.patch(&stage("w", "r")),
            Err(Failure::new("the patch is larger than 8 bytes"))
        );
    }

    #[test]
    fn a_repo_git_cannot_read_reports_why_and_the_others_still_diff() {
        let (root, host, _repo) = fixture();
        let broken = root.path().join("w").join("broken");
        std::fs::create_dir_all(&broken).expect("repo dir");
        std::fs::write(broken.join(".git"), "gitdir: /nowhere\n").expect("write");

        let view = host
            .view("w", Scope::Uncommitted, Instant::now())
            .expect("view");

        assert_eq!(
            view.repos
                .iter()
                .map(|part| (
                    part.repo.as_str(),
                    part.diff.contains("+three"),
                    part.error.is_some()
                ))
                .collect::<Vec<_>>(),
            [("broken", false, true), ("r", true, false)]
        );
    }

    #[test]
    fn a_watched_workspace_reports_a_move_once_and_is_dropped_when_not_read() {
        let (_root, host, repo) = fixture();
        let start = Instant::now();
        let ttl = Duration::from_secs(60);
        host.view("w", Scope::Uncommitted, start).expect("view");
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        std::fs::write(repo.join("a.txt"), "one\nfour\n").expect("edit");
        assert_eq!(host.changed(start, ttl), ["w"]);
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        std::fs::write(repo.join("a.txt"), "one\nfive\n").expect("edit");
        assert_eq!(host.changed(start + ttl, ttl), Vec::<String>::new());
    }

    #[test]
    fn a_read_after_a_move_does_not_hide_it_from_the_watch() {
        let (_root, host, repo) = fixture();
        let start = Instant::now();
        let ttl = Duration::from_secs(60);
        host.view("w", Scope::Uncommitted, start).expect("view");
        std::fs::write(repo.join("a.txt"), "one\nfour\n").expect("edit");
        host.view("w", Scope::Uncommitted, start)
            .expect("another frontend reads the new diff");
        assert_eq!(host.changed(start, ttl), ["w"]);
    }

    #[test]
    fn a_base_branch_limits_the_view_to_its_commits_and_a_missing_one_falls_back() {
        let (_root, host, repo) = fixture();
        let commit = |name: &str| {
            std::fs::write(repo.join(name), "x\n").expect("write");
            git(&repo, &["add", name]);
            git(
                &repo,
                &["-c", "commit.gpgsign=false", "commit", "-q", "-m", name],
            );
        };
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        commit("lower.txt");
        git(&repo, &["update-ref", "refs/remotes/origin/feat/a", "HEAD"]);
        commit("upper.txt");
        let seen = |base: &str| {
            host.view_against("w", Scope::Committed, Some(base), Instant::now())
                .expect("view")
                .repos
                .into_iter()
                .map(|part| {
                    let files = (
                        part.diff.contains("b/lower.txt"),
                        part.diff.contains("b/upper.txt"),
                    );
                    (part.base, files)
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(
            [seen("feat/a"), seen("gone")],
            [
                [(Some("origin/feat/a".to_owned()), (false, true))],
                [(Some("origin/main".to_owned()), (true, true))]
            ]
        );
    }

    #[test]
    fn held_findings_ride_on_the_view_and_a_toggle_is_a_move() {
        let (_root, host, _repo) = fixture();
        let keep = Arc::new(Mutex::new(true));
        let read = Arc::clone(&keep);
        let mark = |keep| HeldMark {
            repo: String::new(),
            file: "a.txt".to_owned(),
            line: 1,
            severity: Tier::Nit,
            keep,
            stale: false,
            summary: "why".to_owned(),
        };
        let host = host.with_held(move |_| vec![mark(*locked(&read))]);
        let (start, ttl) = (Instant::now(), Duration::from_secs(60));

        let view = host.view("w", Scope::Uncommitted, start).expect("view");
        assert_eq!(view.held, [mark(true)]);
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        *locked(&keep) = false;
        assert_eq!(host.changed(start, ttl), ["w"]);
    }
}
