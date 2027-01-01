//! `overbridge sync-main [--merge | --rebase]`: the clean path of `merge-main`.
//!
//! Refuses what the skill refuses, fetches the default branch itself, then merges (or rebases, behind a backup
//! branch). Conflicts that recorded resolutions or `hooks.sync-conflict` settle are committed; the rest stay in place
//! with a capped conflict packet for the skill. `--auto` (the watch) merges and pushes only a sync that needs nobody.
//! One JSON line; exit 0 when current, merged or rebased, else 1.

use ob_shellview::Vocabulary;
use std::path::Path;

use ob_cli::Env;
use ob_cli::stack::{containing, read_stacks};
use ob_config::{ConfigError, RootLayers};
use ob_ws::{Hook, HookContext, Sinks, Site};
use serde_json::{Map, Value};

use crate::git::{Out, run_out};
use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge sync-main [--merge | --rebase] [--check | --auto]";

/// Set on every merge and rebase: replay recorded resolutions, stage them, and show the base in markers.
const RERERE: [&str; 6] = [
    "-c",
    "rerere.enabled=true",
    "-c",
    "rerere.autoupdate=true",
    "-c",
    "merge.conflictStyle=zdiff3",
];
/// Bytes of conflict hunks in one result, and in one file of it.
const PACKET_BYTES: usize = 12_000;
const FILE_BYTES: usize = 4_000;
/// Unchanged lines kept around each conflict hunk.
const CONTEXT_LINES: usize = 3;
/// Commit subjects listed per side of a conflicted file.
const SUBJECTS: &str = "-5";

/// Git in one folder, and the two facts about the branch that are not git's.
pub(crate) trait Repo {
    fn git(&self, args: &[&str]) -> Out;
    /// Layers in this branch's local stack; 0 or 1 when it is not stacked.
    fn stack_layers(&self, branch: &str) -> usize;
    /// Whether a merge or rebase is already in progress.
    fn in_progress(&self) -> bool;
    /// Lets the configured `sync-conflict` commands resolve and stage what they can.
    fn resolve_conflicts(&self) -> bool {
        true
    }
    /// The text of a conflicted file; none when it is gone or not text.
    fn read(&self, path: &str) -> Option<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Checked,
    Current,
    Merged,
    Rebased,
    Conflict,
    Refused,
}

impl Status {
    const fn word(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Current => "current",
            Self::Merged => "merged",
            Self::Rebased => "rebased",
            Self::Conflict => "conflict",
            Self::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ask {
    rebase: bool,
    configured_rebase: bool,
    run: Run,
}

/// What a sync does once it has fetched.
#[derive(Debug, Clone, Copy, Default)]
enum Run {
    #[default]
    Apply,
    Check,
    Auto,
}

/// One unmerged file: what each side did to it, and its conflict hunks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Conflicted {
    path: String,
    /// git's two-letter unmerged code, such as `UU` or `DU`.
    code: String,
    branch: Vec<String>,
    base: Vec<String>,
    hunks: Option<String>,
    truncated: bool,
}

impl Conflicted {
    fn json(&self) -> Value {
        let mut out = Map::new();

        out.insert("path".to_owned(), self.path.clone().into());
        out.insert("code".to_owned(), self.code.clone().into());
        out.insert("branch".to_owned(), self.branch.clone().into());
        out.insert("base".to_owned(), self.base.clone().into());

        if let Some(hunks) = &self.hunks {
            out.insert("hunks".to_owned(), hunks.clone().into());
        }

        if self.truncated {
            out.insert("truncated".to_owned(), true.into());
        }

        Value::Object(out)
    }
}

/// The conflict blocks of `text` with a few lines around each, every run headed by its first line number.
fn hunks(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut wanted: Vec<(usize, usize)> = Vec::new();
    let mut open = None;

    for (at, line) in lines.iter().enumerate() {
        if line.starts_with("<<<<<<< ") {
            open = Some(at);
        }

        if line.starts_with(">>>>>>> ")
            && let Some(from) = open.take()
        {
            let from = from.saturating_sub(CONTEXT_LINES);
            let to = at.saturating_add(CONTEXT_LINES + 1).min(lines.len());

            match wanted.last_mut() {
                Some(last) if from <= last.1 => last.1 = to,
                _ => wanted.push((from, to)),
            }
        }
    }

    wanted
        .into_iter()
        .filter_map(|(from, to)| {
            let block = lines.get(from..to)?.join("\n");

            Some(format!("@@ line {}\n{block}\n", from.saturating_add(1)))
        })
        .collect()
}

/// `text` cut at a character boundary to at most `limit` bytes, and whether it was cut.
fn cut(mut text: String, limit: usize) -> (String, bool) {
    if text.len() <= limit {
        return (text, false);
    }
    text.truncate(text.floor_char_boundary(limit));

    (text, true)
}

fn subjects(repo: &dyn Repo, range: &str, path: &str) -> Vec<String> {
    let log = repo.git(&["log", SUBJECTS, "--format=%h %s", range, "--", path]);

    log.stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The packet of `files`: `tip` is the branch before the sync, so it reads the same in a merge and a rebase.
fn packet(repo: &dyn Repo, files: &[String], tip: &str, origin: &str) -> Vec<Conflicted> {
    // NUL-delimited: the plain form quotes a path with a space
    let status = repo.git(&["status", "--porcelain", "-z", "--untracked-files=no"]);
    let mut left = PACKET_BYTES;

    files
        .iter()
        .map(|path| {
            let code = status
                .stdout
                .split('\0')
                .find(|line| line.get(3..) == Some(path.as_str()))
                .and_then(|line| line.get(..2))
                .unwrap_or("UU");
            let found = repo
                .read(path)
                .map(|text| hunks(&text))
                .filter(|found| !found.is_empty())
                .map(|found| cut(found, FILE_BYTES.min(left)));

            left = left.saturating_sub(found.as_ref().map_or(0, |(text, _)| text.len()));

            Conflicted {
                path: path.clone(),
                code: code.to_owned(),
                branch: subjects(repo, &format!("{origin}..{tip}"), path),
                base: subjects(repo, &format!("{tip}..{origin}"), path),
                truncated: found.as_ref().is_some_and(|(_, cut)| *cut),
                hunks: found.map(|(text, _)| text),
            }
        })
        .collect()
}

/// The paths git says it resolved from a recorded resolution.
fn replayed(out: &Out) -> Vec<String> {
    out.stdout
        .lines()
        .chain(out.stderr.lines())
        .filter_map(|line| {
            line.strip_prefix("Staged '")
                .or_else(|| line.strip_prefix("Resolved '"))?
                .strip_suffix("' using previous resolution.")
        })
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Facts {
    only_mine: bool,
    stale_base: bool,
    safe_to_force: bool,
    old_base_tip: Option<String>,
    remote_tip: Option<String>,
}

impl Facts {
    fn write(&self, out: &mut Map<String, Value>) {
        out.insert("onlyMine".to_owned(), self.only_mine.into());
        out.insert("staleBase".to_owned(), self.stale_base.into());
        out.insert("safeToForce".to_owned(), self.safe_to_force.into());

        if let Some(tip) = &self.old_base_tip {
            out.insert("oldBaseTip".to_owned(), tip.clone().into());
        }

        if let Some(tip) = &self.remote_tip {
            out.insert("remoteTip".to_owned(), tip.clone().into());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Found {
    Unknown,
    Nothing,
    Commit(String),
}

fn remote_tip(repo: &dyn Repo, branch: &str) -> Found {
    let name = format!("refs/heads/{branch}");
    let listed = repo.git(&["ls-remote", "--heads", "origin", &name]);

    if !listed.ok {
        return Found::Unknown;
    }

    if listed.stdout.is_empty() {
        return Found::Nothing;
    }

    if !repo.git(&["fetch", "origin", branch]).ok {
        return Found::Unknown;
    }
    let tracking = format!("refs/remotes/origin/{branch}");
    let tip = repo.git(&["rev-parse", "--verify", &tracking]);

    if tip.ok {
        Found::Commit(tip.stdout)
    } else {
        Found::Unknown
    }
}

fn pushes_to_origin(repo: &dyn Repo, branch: &str) -> bool {
    [
        format!("branch.{branch}.pushRemote"),
        "remote.pushDefault".to_owned(),
        format!("branch.{branch}.remote"),
    ]
    .iter()
    .map(|key| repo.git(&["config", "--get", key]))
    .find(|found| found.ok && !found.stdout.is_empty())
    .is_none_or(|found| found.stdout == "origin")
}

fn only_mine(repo: &dyn Repo, email: &str, origin: &str, tip: &str) -> bool {
    let log = repo.git(&["log", "--format=%ae", &format!("{origin}..{tip}")]);

    !email.is_empty() && log.ok && log.stdout.lines().all(|author| author == email)
}

fn old_base(repo: &dyn Repo, email: &str, origin: &str) -> Found {
    let range = format!("{origin}..HEAD");
    let log = repo.git(&[
        "log",
        "--reverse",
        "--topo-order",
        "--first-parent",
        "--format=%H %ae",
        &range,
    ]);

    if !log.ok || email.is_empty() {
        return Found::Unknown;
    }

    log.stdout
        .lines()
        .map_while(|line| line.split_once(' ').filter(|(_, author)| *author != email))
        .last()
        .map_or(Found::Nothing, |(sha, _)| Found::Commit(sha.to_owned()))
}

fn facts(repo: &dyn Repo, branch: &str, origin: &str, configured_rebase: bool) -> Facts {
    let email = repo.git(&["config", "user.email"]).stdout;
    let remote = remote_tip(repo, branch);
    let base = old_base(repo, &email, origin);
    let (mine, replayed) = match &remote {
        Found::Unknown => (false, false),
        Found::Nothing => (true, pushes_to_origin(repo, branch)),
        Found::Commit(tip) => (
            only_mine(repo, &email, origin, tip),
            repo.git(&["merge-base", "--is-ancestor", tip, "HEAD"]).ok,
        ),
    };
    let unstacked = base == Found::Nothing;
    let old_base_tip = match base {
        Found::Commit(tip) => Some(tip),
        Found::Unknown | Found::Nothing => None,
    };

    Facts {
        only_mine: mine,
        stale_base: old_base_tip.is_some(),
        safe_to_force: configured_rebase && mine && replayed && unstacked,
        old_base_tip,
        remote_tip: match remote {
            Found::Commit(tip) => Some(tip),
            Found::Unknown | Found::Nothing => None,
        },
    }
}

/// What a sync did; its JSON keys come in this order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sync {
    status: Status,
    default_branch: String,
    reason: Option<String>,
    behind: Option<u64>,
    backup: Option<String>,
    files: Option<Vec<String>>,
    replayed: Vec<String>,
    /// The conflicts `hooks.sync-conflict` settled.
    hooked: Vec<String>,
    conflicts: Vec<Conflicted>,
    pushed: bool,
    facts: Facts,
}

impl Sync {
    fn new(status: Status, default_branch: &str) -> Self {
        Self {
            status,
            default_branch: default_branch.to_owned(),
            reason: None,
            behind: None,
            backup: None,
            files: None,
            replayed: Vec::new(),
            hooked: Vec::new(),
            conflicts: Vec::new(),
            pushed: false,
            facts: Facts::default(),
        }
    }

    fn refused(default_branch: &str, reason: String, behind: Option<u64>) -> Self {
        Self {
            reason: Some(reason),
            behind,
            ..Self::new(Status::Refused, default_branch)
        }
    }

    fn json(&self) -> Value {
        let mut out = Map::new();

        out.insert("status".to_owned(), self.status.word().into());
        out.insert(
            "defaultBranch".to_owned(),
            self.default_branch.clone().into(),
        );

        if let Some(reason) = &self.reason {
            out.insert("reason".to_owned(), reason.clone().into());
        }

        if let Some(behind) = self.behind {
            out.insert("behind".to_owned(), behind.into());
        }

        if let Some(backup) = &self.backup {
            out.insert("backup".to_owned(), backup.clone().into());
        }

        if let Some(files) = &self.files {
            out.insert("files".to_owned(), files.clone().into());
        }

        if !self.replayed.is_empty() {
            out.insert("replayed".to_owned(), self.replayed.clone().into());
        }

        if !self.hooked.is_empty() {
            out.insert("hooked".to_owned(), self.hooked.clone().into());
        }

        if self.pushed {
            out.insert("pushed".to_owned(), true.into());
        }
        self.facts.write(&mut out);

        if !self.conflicts.is_empty() {
            let conflicts: Vec<Value> = self.conflicts.iter().map(Conflicted::json).collect();

            out.insert("conflicts".to_owned(), conflicts.into());
        }

        Value::Object(out)
    }

    const fn failed(&self) -> bool {
        matches!(self.status, Status::Refused | Status::Conflict)
    }
}

/// Why the branch cannot be synced at all, or None when it can.
fn refusal(repo: &dyn Repo, branch: &str, default_branch: &str) -> Option<String> {
    if branch.is_empty() {
        return Some("HEAD is detached".to_owned());
    }

    if branch == default_branch {
        return Some(format!("on the base branch {default_branch}"));
    }

    if repo.in_progress() {
        return Some(
            "a merge or rebase is already in progress. Finish or abort it first".to_owned(),
        );
    }

    if !repo
        .git(&["status", "--porcelain", "--untracked-files=no"])
        .stdout
        .is_empty()
    {
        return Some("the working tree has uncommitted changes".to_owned());
    }

    (repo.stack_layers(branch) > 1).then(|| {
        "the branch is in a gh stack. Use gh stack sync. It cascades through every layer".to_owned()
    })
}

pub(crate) fn sync(repo: &dyn Repo, default_branch: &str, ask: Ask) -> Sync {
    let refuse = |reason: String| Sync::refused(default_branch, reason, None);
    let branch = repo.git(&["branch", "--show-current"]).stdout;

    if let Some(reason) = refusal(repo, &branch, default_branch) {
        return refuse(reason);
    }
    let fetched = repo.git(&["fetch", "origin", default_branch]);

    if !fetched.ok {
        return refuse(format!(
            "could not fetch origin {default_branch}: {}",
            fetched.stderr
        ));
    }
    let origin = format!("origin/{default_branch}");
    let behind: u64 = repo
        .git(&["rev-list", "--count", &format!("HEAD..{origin}")])
        .stdout
        .parse()
        .unwrap_or(0);
    let facts = facts(repo, &branch, &origin, ask.configured_rebase);
    let status = match (ask.run, behind) {
        (Run::Check, _) => Some(Status::Checked),
        (_, 0) => Some(Status::Current),
        _ => None,
    };

    if let Some(status) = status {
        return Sync {
            behind: Some(behind),
            facts,
            ..Sync::new(status, default_branch)
        };
    }

    if !matches!(ask.run, Run::Auto) {
        return Sync {
            facts,
            ..apply(repo, default_branch, &branch, behind, ask.rebase)
        };
    }

    unattended(repo, default_branch, &branch, behind, facts)
}

/// A merge and push that needs nobody, or the branch left exactly as it was.
fn unattended(
    repo: &dyn Repo,
    default_branch: &str,
    branch: &str,
    behind: u64,
    facts: Facts,
) -> Sync {
    let tip = repo.git(&["rev-parse", "HEAD"]).stdout;
    let refuse = |reason: &str| Sync::refused(default_branch, reason.to_owned(), Some(behind));

    // a push would publish commits nobody has pushed yet
    if facts.remote_tip.as_deref() != Some(tip.as_str()) {
        return refuse("the branch differs from its copy on origin");
    }
    let done = apply(repo, default_branch, branch, behind, false);

    match done.status {
        Status::Merged if repo.git(&["push", "origin", branch]).ok => Sync {
            pushed: true,
            facts,
            ..done
        },
        Status::Merged if repo.git(&["reset", "--keep", &tip]).ok => {
            refuse("the push was rejected")
        }
        Status::Merged => refuse(&format!(
            "the push was rejected and the unpublished merge could not be undone: run git reset --keep {tip} after saving the worktree's changes"
        )),
        Status::Conflict | Status::Refused => {
            if repo.in_progress() {
                repo.git(&["merge", "--abort"]);
            }

            Sync { facts, ..done }
        }
        Status::Checked | Status::Current | Status::Rebased => Sync { facts, ..done },
    }
}

fn apply(repo: &dyn Repo, default_branch: &str, branch: &str, behind: u64, rebase: bool) -> Sync {
    let origin = format!("origin/{default_branch}");
    let mut done = Sync {
        behind: Some(behind),
        ..Sync::new(
            if rebase {
                Status::Rebased
            } else {
                Status::Merged
            },
            default_branch,
        )
    };
    let tip = repo.git(&["rev-parse", "HEAD"]).stdout;
    let git = |args: &[&str]| repo.git(&[RERERE.as_slice(), args].concat());
    let mut result = if rebase {
        let backup = format!("{branch}-pre-rebase-backup");
        let saved = repo.git(&["branch", "-f", &backup, "HEAD"]);

        // no backup, no rewrite: the old tip must stay recoverable
        if !saved.ok {
            return Sync::refused(
                default_branch,
                format!("could not make {backup}: {}", saved.stderr),
                Some(behind),
            );
        }
        done.backup = Some(backup);
        git(&["rebase", &origin])
    } else {
        git(&["merge", "--no-edit", &origin])
    };

    while !result.ok {
        let settled = replayed(&result);
        let mut files = unmerged(repo);

        let conflicted = !files.is_empty() || !settled.is_empty();
        let mut hook_passed = true;

        if !files.is_empty() && !rebase {
            hook_passed = repo.resolve_conflicts();
            let left = unmerged(repo);

            done.hooked = files
                .into_iter()
                .filter(|path| !left.contains(path))
                .collect();
            files = left;
        }
        let stopped = repo.in_progress();

        done.replayed.extend(settled);

        if !files.is_empty() {
            done.status = Status::Conflict;
            done.conflicts = packet(repo, &files, &tip, &origin);
            done.files = Some(files);

            return done;
        }

        // a failure with no conflict is a hook or a lock: committing here would skip pre-merge-commit
        if !stopped || !conflicted {
            return Sync::refused(default_branch, said(&result), Some(behind));
        }
        // a failed hook may have staged half its work
        if !hook_passed {
            let reason = "the sync-conflict hook failed; check what it staged before committing";

            return Sync::refused(default_branch, reason.to_owned(), Some(behind));
        }
        // everything is resolved and staged: finish the commit, which may stop again in a rebase
        result = if rebase {
            git(&["-c", "core.editor=true", "rebase", "--continue"])
        } else {
            git(&["commit", "--no-edit"])
        };

        if !result.ok && unmerged(repo).is_empty() && replayed(&result).is_empty() {
            return Sync::refused(default_branch, said(&result), Some(behind));
        }
    }

    done
}

fn unmerged(repo: &dyn Repo) -> Vec<String> {
    repo.git(&["diff", "--name-only", "-z", "--diff-filter=U"])
        .stdout
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// git's own words for a failure.
fn said(out: &Out) -> String {
    [out.stderr.as_str(), out.stdout.as_str()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or("git failed")
        .to_owned()
}

struct Worktree<'a> {
    dir: &'a Path,
    git_dir: String,
    layers: Vec<String>,
    branch: String,
    env: &'a Env,
    repo: Option<String>,
}

impl Repo for Worktree<'_> {
    fn resolve_conflicts(&self) -> bool {
        let Some(repo) = &self.repo else { return true };
        let site = Site {
            root: &self.env.root,
            worktree: self.dir,
            own: "overbridge",
            vocabulary: self.env.vocabulary,
        };
        let context = HookContext {
            ws: self.env.name.as_deref().unwrap_or_default(),
            repo,
            branch: Some(&self.branch),
            pr: None,
        };
        // the result is JSON on stdout, so everything a hook says goes to stderr
        let (mut log, mut err) = (std::io::stderr(), std::io::stderr());
        let mut sinks = Sinks {
            log: &mut log,
            err: &mut err,
        };

        ob_ws::run(&site, Hook::SyncConflict, &context, &mut sinks).ok
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(path)).ok()
    }

    fn git(&self, args: &[&str]) -> Out {
        run_out(self.dir, args)
    }

    fn stack_layers(&self, branch: &str) -> usize {
        if self.layers.iter().any(|name| name == branch) {
            self.layers.len()
        } else {
            0
        }
    }

    fn in_progress(&self) -> bool {
        ["MERGE_HEAD", "rebase-merge", "rebase-apply"]
            .iter()
            .any(|name| Path::new(&self.git_dir).join(name).exists())
    }
}

/// The default branch of `repo`: its `repos.toml` entry, else the bare clone's HEAD.
fn default_of(env: &Env, repo: &str) -> Option<String> {
    let text = std::fs::read_to_string(env.root.join("repos.toml")).ok()?;
    let data: toml::Table = toml::from_str(&text).ok()?;
    let spec = data.get("repos")?.as_table()?.get(repo)?.as_table()?;

    if let Some(toml::Value::String(branch)) = spec.get("default_branch")
        && !branch.is_empty()
    {
        return Some(branch.clone());
    }
    let bare = env.root.join(".bare").join(format!("{repo}.git"));
    let head = run_out(&bare, &["symbolic-ref", "--short", "HEAD"]);

    (head.ok && !head.stdout.is_empty()).then_some(head.stdout)
}

fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// Whether `sync.strategy` of the worktree's config asks for a rebase.
fn configured_rebase(
    (root, vocabulary): (&Path, Vocabulary),
    dir: &Path,
    repo: Option<&str>,
    owner_of: impl FnOnce(&RootLayers) -> Option<String>,
) -> Result<bool, ConfigError> {
    let layers = ob_config::load_root_layers(&root.join("config.yml"), vocabulary)?;
    let owner = owner_of(&layers);
    let config =
        ob_config::load_config_file(&dir.join("overbridge.yml"), repo, &layers, owner.as_deref())?;

    Ok(config.pointer("/sync/strategy").and_then(Value::as_str) == Some("rebase"))
}

/// `sync-main` with its arguments after the command word.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let check = args.contains(&"--check");
    let auto = args.contains(&"--auto");
    let words: Vec<&str> = args
        .iter()
        .copied()
        .filter(|arg| *arg != "--check" && *arg != "--auto")
        .collect();
    let asked_rebase = match words.as_slice() {
        [] => None,
        ["--merge"] => Some(false),
        ["--rebase"] => Some(true),
        _ => return refuse(io, USAGE),
    };
    let top = run_out(&env.cwd, &["rev-parse", "--show-toplevel"]);

    if !top.ok || top.stdout.is_empty() {
        return refuse(io, "run this from inside a repo worktree");
    }
    let dir = Path::new(&top.stdout);
    let git_dir = run_out(dir, &["rev-parse", "--absolute-git-dir"]).stdout;
    let repo_name = ob_cli::env::repo_of(&env.root, dir);
    let default_branch = match &repo_name {
        Some(name) => match default_of(env, name) {
            Some(branch) => branch,
            None => return refuse(io, &format!("cannot find the default branch of {name}")),
        },
        None => "main".to_owned(),
    };
    // a branch cut from another one syncs with that one
    let claimed = repo_name
        .as_deref()
        .zip(env.name.as_deref())
        .map(|(repo, ws)| ob_cli::env::claim_base(&env.root, ws, repo))
        .transpose();
    let base_branch = match claimed {
        Ok(found) => found.flatten().unwrap_or(default_branch),
        Err(fault) => return refuse(io, &fault.to_string()),
    };
    let branch = run_out(dir, &["branch", "--show-current"]).stdout;
    let layers: Vec<String> = repo_name
        .as_ref()
        .and_then(|name| {
            let stacks = read_stacks(&env.root.join(".bare").join(format!("{name}.git")))?;

            containing(&stacks, &branch).map(|stack| {
                stack
                    .layers
                    .iter()
                    .map(|layer| layer.branch.clone())
                    .collect()
            })
        })
        .unwrap_or_default();
    let tree = Worktree {
        dir,
        git_dir,
        layers,
        branch,
        env,
        repo: repo_name.clone(),
    };
    let owner_of = |layers: &RootLayers| {
        repo_name
            .as_deref()
            .and_then(|name| ob_cli::repos::owner_of(env, layers.to_json(), name).flatten())
    };
    let configured = configured_rebase(
        (&env.root, env.vocabulary),
        dir,
        repo_name.as_deref(),
        owner_of,
    );
    let configured_rebase = matches!(configured, Ok(true));
    let rebase = match asked_rebase.map_or(configured, Ok) {
        Ok(rebase) => rebase,
        Err(error) => return refuse(io, &error.to_string()),
    };
    let ask = Ask {
        rebase,
        configured_rebase,
        run: match (check, auto) {
            (true, _) => Run::Check,
            (false, true) => Run::Auto,
            (false, false) => Run::Apply,
        },
    };

    if auto && rebase {
        return refuse(io, "--auto only merges; sync.strategy is rebase");
    }
    let result = sync(&tree, &base_branch, ask);

    writeln!(io.out, "{}", result.json()).unwrap_or_default();

    Exit::Code(i32::from(result.failed()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@x")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();

        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", file]);
    }

    /// A clone on `feat/x` with one commit of its own, and a second clone that lands commits on origin's main.
    struct World {
        _dir: tempfile::TempDir,
        work: std::path::PathBuf,
        other: std::path::PathBuf,
        layers: usize,
        /// Stands in for `hooks.sync-conflict`: the text it writes over a conflicted `shared.txt`.
        hook: Option<&'static str>,
        hook_fails: bool,
    }

    impl World {
        fn new(layers: usize) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().canonicalize().unwrap();
            let (origin, work, other) = (
                base.join("origin.git"),
                base.join("work"),
                base.join("other"),
            );
            let text = |path: &Path| path.to_str().unwrap().to_owned();

            git(
                &base,
                &["init", "-q", "--bare", "-b", "main", &text(&origin)],
            );
            git(&base, &["clone", "-q", &text(&origin), &text(&work)]);
            // sync runs git itself, so the identity it commits with must come from the clone, not this test's environment
            git(&work, &["config", "user.name", "t"]);
            git(&work, &["config", "user.email", "t@x"]);
            commit(&work, "a.txt", "a\n");
            git(&work, &["push", "-q", "origin", "HEAD:main"]);
            git(&base, &["clone", "-q", &text(&origin), &text(&other)]);
            git(&work, &["checkout", "-q", "-b", "feat/x"]);
            commit(&work, "mine.txt", "mine\n");

            Self {
                _dir: dir,
                work,
                other,
                layers,
                hook: None,
                hook_fails: false,
            }
        }

        fn land(&self, file: &str, text: &str) {
            commit(&self.other, file, text);
            git(&self.other, &["push", "-q", "origin", "HEAD:main"]);
        }

        fn sync(&self, rebase: bool) -> Value {
            let ask = Ask {
                rebase,
                configured_rebase: rebase,
                run: Run::Apply,
            };

            sync(self, "main", ask).json()
        }

        fn checked(&self) -> Value {
            let ask = Ask {
                rebase: true,
                configured_rebase: true,
                run: Run::Check,
            };

            sync(self, "main", ask).json()
        }

        fn auto(&self) -> Value {
            let ask = Ask {
                run: Run::Auto,
                ..Ask::default()
            };

            sync(self, "main", ask).json()
        }

        fn commit_as(dir: &Path, file: &str, author: &str) {
            std::fs::write(dir.join(file), file).unwrap();
            git(dir, &["add", "-A"]);
            git(dir, &["commit", "-q", "-m", file, "--author", author]);
        }
    }

    impl Repo for World {
        fn git(&self, args: &[&str]) -> Out {
            run_out(&self.work, args)
        }

        fn stack_layers(&self, _: &str) -> usize {
            self.layers
        }

        fn read(&self, path: &str) -> Option<String> {
            std::fs::read_to_string(self.work.join(path)).ok()
        }

        fn resolve_conflicts(&self) -> bool {
            if let Some(text) = self.hook {
                std::fs::write(self.work.join("shared.txt"), text).unwrap();
                git(&self.work, &["add", "shared.txt"]);
            }

            !self.hook_fails
        }

        fn in_progress(&self) -> bool {
            ["MERGE_HEAD", "rebase-merge"]
                .iter()
                .any(|name| self.work.join(".git").join(name).exists())
        }
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[rstest::rstest]
    #[case::unset("", false)]
    #[case::merge("sync:\n  strategy: merge\n", false)]
    #[case::rebase("sync:\n  strategy: rebase\n", true)]
    fn the_repo_config_picks_the_strategy(#[case] yaml: &str, #[case] rebase: bool) {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(dir.path().join("overbridge.yml"), yaml).unwrap();

        assert_eq!(
            configured_rebase(
                (dir.path(), ob_provider_all::PROVIDERS.vocabulary()),
                dir.path(),
                None,
                |_| None
            )
            .unwrap(),
            rebase
        );
    }

    #[test]
    fn an_owner_layer_picks_the_strategy() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("config.yml"),
            "owners:\n  o:\n    sync:\n      strategy: rebase\n",
        )
        .unwrap();

        let rebase = configured_rebase(
            (dir.path(), ob_provider_all::PROVIDERS.vocabulary()),
            dir.path(),
            None,
            |_| Some("o".to_owned()),
        );

        assert!(rebase.unwrap());
    }

    #[test]
    fn nothing_new_on_the_default_branch_is_current() {
        assert_eq!(
            World::new(0).sync(false),
            json(
                r#"{"status":"current","defaultBranch":"main","behind":0,"onlyMine":true,"staleBase":false,"safeToForce":false}"#
            )
        );
    }

    #[test]
    fn a_merge_makes_a_merge_commit_and_never_pushes() {
        let world = World::new(0);
        world.land("theirs.txt", "theirs\n");

        assert_eq!(
            world.sync(false),
            json(
                r#"{"status":"merged","defaultBranch":"main","behind":1,"onlyMine":true,"staleBase":false,"safeToForce":false}"#
            )
        );
        assert_eq!(
            world
                .git(&["rev-list", "--merges", "--count", "HEAD"])
                .stdout,
            "1"
        );
        assert!(
            !world
                .git(&["rev-list", "--count", "origin/feat/x..HEAD"])
                .ok
        );
    }

    #[test]
    fn a_rebase_keeps_the_old_tip_on_a_backup_branch() {
        let world = World::new(0);
        world.land("theirs.txt", "theirs\n");
        let before = world.git(&["rev-parse", "HEAD"]).stdout;

        assert_eq!(
            world.sync(true),
            json(
                r#"{"status":"rebased","defaultBranch":"main","behind":1,"backup":"feat/x-pre-rebase-backup","onlyMine":true,"staleBase":false,"safeToForce":true}"#
            )
        );
        assert_eq!(
            world.git(&["rev-parse", "feat/x-pre-rebase-backup"]).stdout,
            before
        );
        assert_eq!(
            world
                .git(&["rev-list", "--merges", "--count", "HEAD"])
                .stdout,
            "0"
        );
    }

    #[test]
    fn a_conflict_stops_names_the_files_and_blocks_a_second_run() {
        let world = World::new(0);
        commit(&world.work, "shared.txt", "mine\n");
        world.land("shared.txt", "theirs\n");

        let mut found = world.sync(false);
        let conflicts = found.as_object_mut().unwrap().remove("conflicts").unwrap();

        assert_eq!(
            found,
            json(
                r#"{"status":"conflict","defaultBranch":"main","behind":1,"files":["shared.txt"],"onlyMine":true,"staleBase":false,"safeToForce":false}"#
            )
        );
        assert_eq!(conflicts[0]["code"], "AA");
        let hunks = conflicts[0]["hunks"].as_str().unwrap();

        assert!(
            hunks.starts_with("@@ line 1\n<<<<<<< HEAD\nmine\n||||||| "),
            "{hunks}"
        );
        assert!(
            hunks.ends_with("\n=======\ntheirs\n>>>>>>> origin/main\n"),
            "{hunks}"
        );
        assert!(
            conflicts[0]["base"][0]
                .as_str()
                .unwrap()
                .ends_with(" shared.txt")
        );
        assert_eq!(
            world.sync(false),
            json(
                r#"{"status":"refused","defaultBranch":"main","reason":"a merge or rebase is already in progress. Finish or abort it first","onlyMine":false,"staleBase":false,"safeToForce":false}"#
            )
        );
    }

    #[test]
    fn a_rebase_conflict_keeps_the_backup_in_the_result() {
        let world = World::new(0);
        commit(&world.work, "shared.txt", "mine\n");
        world.land("shared.txt", "theirs\n");

        let mut found = world.sync(true);
        found.as_object_mut().unwrap().remove("conflicts");

        assert_eq!(
            found,
            json(
                r#"{"status":"conflict","defaultBranch":"main","behind":1,"backup":"feat/x-pre-rebase-backup","files":["shared.txt"],"onlyMine":true,"staleBase":false,"safeToForce":true}"#
            )
        );
    }

    #[test]
    fn a_resolution_recorded_once_is_replayed_and_committed() {
        let world = World::new(0);
        commit(&world.work, "shared.txt", "mine\n");
        world.land("shared.txt", "theirs\n");
        let before = world.git(&["rev-parse", "HEAD"]).stdout;
        world.sync(false);
        commit(&world.work, "shared.txt", "both\n");
        world.git(&["reset", "--hard", &before]);

        let found = world.sync(false);

        assert_eq!(
            (found["status"].clone(), found["replayed"].clone()),
            (Value::from("merged"), json(r#"["shared.txt"]"#))
        );
        assert_eq!(world.read("shared.txt").unwrap(), "both\n");
        assert!(!world.in_progress());
    }

    #[test]
    fn a_rebase_replays_past_each_commit_that_stops_again() {
        let world = World::new(0);
        commit(&world.work, "shared.txt", "mine\n");
        commit(&world.work, "two.txt", "mine two\n");
        world.land("shared.txt", "theirs\n");
        world.land("two.txt", "theirs two\n");
        let before = world.git(&["rev-parse", "HEAD"]).stdout;
        world.sync(true);

        for (file, text) in [("shared.txt", "both\n"), ("two.txt", "both two\n")] {
            std::fs::write(world.work.join(file), text).unwrap();
            git(&world.work, &["add", file]);
            world.git(&[
                "-c",
                "rerere.enabled=true",
                "-c",
                "core.editor=true",
                "rebase",
                "--continue",
            ]);
        }
        world.git(&["reset", "--hard", &before]);

        assert_eq!(
            world.sync(true)["replayed"],
            json(r#"["shared.txt","two.txt"]"#)
        );
        assert!(!world.in_progress());
    }

    #[test]
    fn a_conflicted_path_with_a_space_keeps_its_code() {
        let world = World::new(0);
        commit(&world.work, "a b.txt", "mine\n");
        world.land("a b.txt", "theirs\n");

        assert_eq!(world.sync(false)["conflicts"][0]["code"], "AA");
    }

    #[test]
    fn auto_pushes_a_clean_merge_and_undoes_a_conflict() {
        let clean = World::new(0);
        git(&clean.work, &["push", "-q", "origin", "feat/x"]);
        clean.land("theirs.txt", "theirs\n");
        let stuck = World::new(0);
        commit(&stuck.work, "shared.txt", "mine\n");
        git(&stuck.work, &["push", "-q", "origin", "feat/x"]);
        stuck.land("shared.txt", "theirs\n");
        let before = stuck.git(&["rev-parse", "HEAD"]).stdout;

        assert_eq!(clean.auto()["pushed"], true);
        assert_eq!(
            clean.git(&["rev-parse", "origin/feat/x"]).stdout,
            clean.git(&["rev-parse", "HEAD"]).stdout
        );
        assert_eq!(stuck.auto()["status"], "conflict");
        assert_eq!(stuck.git(&["rev-parse", "HEAD"]).stdout, before);
        assert!(!stuck.in_progress());
    }

    #[test]
    fn what_the_conflict_hook_stages_is_committed() {
        let mut world = World::new(0);
        world.hook = Some("regenerated\n");
        commit(&world.work, "shared.txt", "mine\n");
        world.land("shared.txt", "theirs\n");

        assert_eq!(world.sync(false)["hooked"], json(r#"["shared.txt"]"#));
        assert_eq!(world.read("shared.txt").unwrap(), "regenerated\n");
        assert!(!world.in_progress());
    }

    #[test]
    fn a_hook_that_fails_after_staging_commits_nothing() {
        let mut world = World::new(0);
        world.hook = Some("half done\n");
        world.hook_fails = true;
        commit(&world.work, "shared.txt", "mine\n");
        world.land("shared.txt", "theirs\n");

        assert_eq!(world.sync(false)["status"], "refused");
        assert!(world.in_progress());
    }

    #[test]
    fn auto_never_publishes_unpushed_commits() {
        let world = World::new(0);
        world.land("theirs.txt", "theirs\n");

        assert_eq!(
            world.auto()["reason"],
            "the branch differs from its copy on origin"
        );
    }

    fn flags(value: &Value) -> [bool; 3] {
        ["onlyMine", "staleBase", "safeToForce"].map(|key| value[key].as_bool().unwrap())
    }

    #[test]
    fn a_pushed_branch_of_ones_own_is_safe_to_force_until_someone_else_pushes() {
        let world = World::new(0);
        git(&world.work, &["push", "-q", "origin", "feat/x"]);

        assert_eq!(flags(&world.checked()), [true, false, true]);

        git(&world.other, &["fetch", "-q", "origin"]);
        git(&world.other, &["checkout", "-q", "feat/x"]);
        World::commit_as(&world.other, "theirs.txt", "o <o@x>");
        git(&world.other, &["push", "-q", "origin", "feat/x"]);

        assert_eq!(flags(&world.checked()), [false, false, false]);
    }

    #[test]
    fn the_judged_remote_tip_is_reported_for_the_lease() {
        let world = World::new(0);
        git(&world.work, &["push", "-q", "origin", "feat/x"]);
        let tip = world.git(&["rev-parse", "HEAD"]).stdout;

        assert_eq!(world.checked()["remoteTip"], Value::from(tip));
    }

    #[test]
    fn a_branch_that_pushes_to_another_remote_is_never_safe() {
        let world = World::new(0);
        git(&world.work, &["config", "branch.feat/x.pushRemote", "fork"]);

        assert_eq!(flags(&world.checked()), [true, false, false]);
    }

    #[test]
    fn another_persons_commit_under_ones_own_is_a_stale_base() {
        let world = World::new(0);
        git(&world.work, &["checkout", "-q", "-B", "feat/x", "main"]);
        World::commit_as(&world.work, "theirs.txt", "o <o@x>");
        let theirs = world.git(&["rev-parse", "HEAD"]).stdout;
        commit(&world.work, "mine.txt", "mine\n");

        let checked = world.checked();

        assert_eq!(flags(&checked), [true, true, false]);
        assert_eq!(checked["oldBaseTip"], Value::from(theirs));
    }

    #[test]
    fn an_unknown_author_or_an_unreachable_origin_is_never_safe() {
        let nameless = World::new(0);
        git(&nameless.work, &["push", "-q", "origin", "feat/x"]);
        git(&nameless.work, &["config", "user.email", ""]);
        let cut_off = World::new(0);

        assert_eq!(flags(&nameless.checked()), [false, false, false]);
        assert_eq!(remote_tip(&cut_off, "feat/x"), Found::Nothing);
        git(
            &cut_off.work,
            &["remote", "set-url", "origin", "/nonexistent"],
        );
        assert_eq!(remote_tip(&cut_off, "feat/x"), Found::Unknown);
    }

    #[test]
    fn refusals_say_why() {
        let default = World::new(0);
        git(&default.work, &["checkout", "-q", "main"]);
        let detached = World::new(0);
        git(&detached.work, &["checkout", "-q", "--detach"]);
        let dirty = World::new(0);
        std::fs::write(dirty.work.join("mine.txt"), "changed\n").unwrap();
        let stacked = World::new(2);

        let reasons: Vec<Value> = [&default, &detached, &dirty, &stacked]
            .iter()
            .map(|world| world.sync(false)["reason"].clone())
            .collect();

        assert_eq!(
            reasons,
            vec![
                json(r#""on the base branch main""#),
                json(r#""HEAD is detached""#),
                json(r#""the working tree has uncommitted changes""#),
                json(
                    r#""the branch is in a gh stack. Use gh stack sync. It cascades through every layer""#
                ),
            ]
        );
    }
}
