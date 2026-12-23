//! The turn's trees.
//!
//! On `UserPromptSubmit` each repo worktree of the workspace is written as a tree object (tracked and
//! untracked files, ignored ones left out) through a throwaway index, so the repo's own index is never touched; on `Stop`
//! the same is done again and the turn is closed in the ring.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use crate::diffcache::{
    CACHE_MAX_AGE, MIN_CONTEXT, focused_diff_args, prune_diff_cache, write_cached_diff,
};
use crate::gitexec::{run, run_trim};
use crate::js::{ms_float, write_atomic};
use crate::ring::{
    self, EndExtra, MAX_TURN_FILES, Trees, TurnFile, end_turn, prompt_title, start_turn,
};

/// The hook holds the prompt while it runs, so repos together get about this long: no repo starts once it is spent.
pub const SNAPSHOT_BUDGET: Duration = Duration::from_secs(15);

/// Each git call's limit.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Set to anything to stop the hook taking turn snapshots.
pub const NO_SNAPSHOT_ENV: &str = "OVERBRIDGE_NO_TURN_SNAPSHOT";

/// What the throwaway index starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// `git read-tree HEAD`, as TypeScript does: no cached stat data, so `add -A` hashes every tracked file.
    Head,
    /// A copy of the worktree's own index: its stat data lets `add -A` skip every file that did not change. The tree is
    /// the same (`add -A` makes the index match the worktree); a copy that cannot be read falls back to `Head`.
    #[default]
    Index,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub budget: Duration,
    pub git_timeout: Duration,
    pub disabled: bool,
    pub seed: Seed,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            budget: SNAPSHOT_BUDGET,
            git_timeout: GIT_TIMEOUT,
            disabled: false,
            seed: Seed::default(),
        }
    }
}

impl Options {
    /// Defaults, with `OVERBRIDGE_NO_TURN_SNAPSHOT` read.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            disabled: std::env::var_os(NO_SNAPSHOT_ENV).is_some_and(|value| !value.is_empty()),
            ..Self::default()
        }
    }
}

#[must_use]
pub fn turn_snapshot_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("turn").join(format!("{ws}.json"))
}

/// Whether the index holds an entry `git ls-files -v` tags other than plain cached (`H`): assume-unchanged, skip-worktree or fsmonitor-valid.
fn has_flagged_entries(dir: &Path, index: &Path, timeout: Duration) -> bool {
    run(dir, &["ls-files", "-v"], Some(index), timeout)
        .is_none_or(|listing| listing.lines().any(|line| !line.starts_with("H ")))
}

/// The copy keeps the index's mtime: git re-reads a file written since then, and a newer mtime would hide an edit that kept
/// its size.
fn copy_index(from: &Path, to: &Path) -> io::Result<()> {
    let written = fs::metadata(from)?.modified()?;
    fs::copy(from, to)?;

    fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(written)
}

fn seeded(dir: &Path, index: &Path, seed: Seed, timeout: Duration) {
    if seed == Seed::Index {
        let own = run_trim(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
            None,
            timeout,
        );

        // `add -A` trusts the stat data of an assume-unchanged or skip-worktree entry and misses its edits
        let copied = own.is_some_and(|path| copy_index(Path::new(&path), index).is_ok());

        if copied && !has_flagged_entries(dir, index, timeout) {
            return;
        }

        fs::remove_file(index).unwrap_or_default();
    }

    // no commit yet: start from an empty index
    run(dir, &["read-tree", "HEAD"], Some(index), timeout);
}

fn tree_of(dir: &Path, tmp: &Path, seed: Seed, timeout: Duration) -> Option<String> {
    let index = tmp.join("index");
    fs::remove_file(&index).unwrap_or_default();
    seeded(dir, &index, seed, timeout);
    run(dir, &["add", "-A", "--", "."], Some(&index), timeout)?;

    run_trim(dir, &["write-tree"], Some(&index), timeout).filter(|text| !text.is_empty())
}

/// The tree object of `dir`'s worktree as it is now (HEAD plus every change, untracked files included); `None` when git fails.
#[must_use]
pub fn worktree_tree(dir: &Path, options: &Options) -> Option<String> {
    let tmp = tempfile::Builder::new()
        .prefix("overbridge-turn-")
        .tempdir()
        .ok()?;

    tree_of(dir, tmp.path(), options.seed, options.git_timeout).or_else(|| {
        (options.seed == Seed::Index)
            .then(|| tree_of(dir, tmp.path(), Seed::Head, options.git_timeout))
            .flatten()
    })
}

/// The repo worktrees directly under a workspace folder: its subfolders holding a `.git`, sorted.
#[must_use]
pub fn workspace_repos(ws_dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(ws_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|err| err.file_name().into_string().ok())
        .filter(|name| {
            !name.starts_with('.') && fs::metadata(ws_dir.join(name).join(".git")).is_ok()
        })
        .collect();

    names.sort();

    names
}

/// Each repo's worktree tree as it is now, for the repos named; repos where git fails are left out.
fn trees_now(ws_dir: &Path, repos: &[String], options: &Options) -> Trees {
    let deadline = Instant::now()
        .checked_add(options.budget)
        .unwrap_or_else(Instant::now);
    let mut found = Trees::new();

    for repo in repos {
        if Instant::now() > deadline {
            break;
        }

        if let Some(tree) = worktree_tree(&ws_dir.join(repo), options) {
            found.push((repo.clone(), tree));
        }
    }

    found
}

fn trees_value(trees: &Trees) -> Value {
    Value::Object(
        trees
            .iter()
            .map(|(rule, text)| (rule.clone(), Value::from(text.as_str())))
            .collect::<Map<_, _>>(),
    )
}

/// Record every repo's tree as the start of a turn at epoch ms `started.0` for the prompt `started.1`; repos where git fails are left out, so a turn diff never guesses.
///
/// # Errors
///
/// The I/O error when the previous snapshot cannot be removed or the snapshot or ring cannot be written.
pub fn record(
    meta: &Path,
    ws_dir: &Path,
    ws: &str,
    started: (i64, Option<&str>),
    options: &Options,
) -> io::Result<()> {
    let (now_ms, prompt) = started;
    let file = turn_snapshot_path(meta, ws);

    if options.disabled {
        return remove(&file);
    }

    let trees = trees_now(ws_dir, &workspace_repos(ws_dir), options);

    // nothing recorded: drop the last turn's start rather than let the turn view diff from the wrong point
    if trees.is_empty() {
        return remove(&file);
    }

    let mut doc = Map::new();
    doc.insert("at".to_owned(), Value::from(now_ms));
    doc.insert("trees".to_owned(), trees_value(&trees));
    fs::create_dir_all(meta.join("turn"))?;
    write_atomic(&file, Value::Object(doc).to_string().as_bytes(), None)?;

    // a turn that was interrupted fired no Stop: it ended where this one begins
    let at = ms_float(now_ms);
    let ring = end_turn(&ring::read(meta, ws), &trees, &EndExtra::default());

    ring::write(
        meta,
        ws,
        &start_turn(&ring, at, trees, prompt_title(prompt)),
    )
}

fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// The turn stopped: record each repo's tree now as the newest turn's end, so its panel diffs exactly start to end.
///
/// # Errors
///
/// The I/O error when the ring or a cached diff cannot be written.
pub fn close_turn(meta: &Path, ws_dir: &Path, ws: &str, options: &Options) -> io::Result<()> {
    if options.disabled {
        return Ok(());
    }

    let ring = ring::read(meta, ws);
    let Some(last) = ring.last().filter(|text| text.end.is_none()) else {
        return Ok(());
    };
    let began = Instant::now();
    let repos: Vec<String> = last.start.iter().map(|(rule, _)| rule.clone()).collect();
    let end = trees_now(ws_dir, &repos, options);

    if end.is_empty() {
        return Ok(());
    }

    // the extra git reads stop once the snapshot budget is spent: the panel and viewer then run git themselves
    let spent = || began.elapsed() > options.budget;
    let files = if spent() {
        Vec::new()
    } else {
        turn_files(ws_dir, &last.start, &end, options.git_timeout)
    };

    let ended_at = ms_float(crate::now_ms());

    ring::write(
        meta,
        ws,
        &end_turn(
            &ring,
            &end,
            &EndExtra {
                ended_at: Some(ended_at),
                files: Some(files),
            },
        ),
    )?;

    if spent() {
        return Ok(());
    }

    precompute_diffs(meta, ws_dir, &last.start, &end, options.git_timeout);
    prune_diff_cache(meta, SystemTime::now(), CACHE_MAX_AGE);

    Ok(())
}

fn changed(start: &Trees, end: &Trees) -> Vec<(String, String, String)> {
    start
        .iter()
        .filter_map(|(repo, base)| {
            let target = end
                .iter()
                .find(|(rule, _)| rule == repo)
                .map(|(_, text)| text)?;

            (target != base).then(|| (repo.clone(), base.clone(), target.clone()))
        })
        .collect()
}

/// `^(\d+|-)\t(\d+|-)\t(.+)$` over one `--numstat` line.
fn numstat_row(line: &str) -> Option<(f64, f64, &str)> {
    let mut cols = line.splitn(3, '\t');
    let count = |text: &str| match text {
        "-" => Some(0.0),
        dir if !dir.is_empty() && dir.bytes().all(|right| right.is_ascii_digit()) => {
            dir.parse::<f64>().ok()
        }
        _ => None,
    };
    let (added, deleted, path) = (count(cols.next()?)?, count(cols.next()?)?, cols.next()?);

    (!path.is_empty()).then_some((added, deleted, path))
}

/// Each changed file between the two trees of every repo, largest change first; a repo where git fails adds none.
#[must_use]
pub fn turn_files(ws_dir: &Path, start: &Trees, end: &Trees, timeout: Duration) -> Vec<TurnFile> {
    let mut out = Vec::new();

    for (repo, base, target) in changed(start, end) {
        let args = [
            "-c",
            "core.quotepath=off",
            "diff",
            "--numstat",
            "--no-renames",
            "--no-ext-diff",
            &base,
            &target,
            "--",
        ];

        let Some(text) = run_trim(&ws_dir.join(&repo), &args, None, timeout) else {
            continue;
        };

        for line in text.split('\n') {
            if let Some((added, deleted, path)) = numstat_row(line) {
                out.push(TurnFile {
                    repo: repo.clone(),
                    path: path.to_owned(),
                    added,
                    deleted,
                });
            }
        }
    }

    out.sort_by(|arg, right| (right.added + right.deleted).total_cmp(&(arg.added + arg.deleted)));
    out.truncate(MAX_TURN_FILES);

    out
}

/// The turn's raw diff, kept for the viewer: the turn panel then moves between turns without running git.
fn precompute_diffs(meta: &Path, ws_dir: &Path, start: &Trees, end: &Trees, timeout: Duration) {
    for (repo, base, target) in changed(start, end) {
        let args = focused_diff_args(MIN_CONTEXT, &base, Some(&target));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();

        if let Some(raw) = run(&ws_dir.join(&repo), &args, None, timeout) {
            write_cached_diff(meta, &base, &target, MIN_CONTEXT, &raw);
        }
    }
}

/// The recorded turn start (`<meta>/turn/<ws>.json`), or `None` when none was taken.
#[must_use]
pub fn read_start(meta: &Path, ws: &str) -> Option<(f64, Trees)> {
    let Value::Object(raw) =
        serde_json::from_slice(&fs::read(turn_snapshot_path(meta, ws)).ok()?).ok()?
    else {
        return None;
    };
    let at = raw.get("at")?.as_f64()?;
    let trees = raw.get("trees")?.as_object()?;
    let kept = trees
        .iter()
        .filter_map(|(repo, tree)| {
            tree.as_str()
                .filter(|text| {
                    (40..=64).contains(&text.len())
                        && text
                            .bytes()
                            .all(|right| right.is_ascii_hexdigit() && !right.is_ascii_uppercase())
                })
                .map(|text| (repo.clone(), text.to_owned()))
        })
        .collect();

    Some((at, kept))
}
