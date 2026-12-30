//! The turn's trees: each repo worktree is written as a tree on `UserPromptSubmit` and again on `Stop`, which closes
//! the turn.
//!
//! Trees hold tracked and untracked files, not ignored ones, via a throwaway index so the repo's own is never touched.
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

/// The hook holds the prompt meanwhile, so repos together get about this long: no repo starts once it is spent.
pub const SNAPSHOT_BUDGET: Duration = Duration::from_secs(15);

/// The turn's end waits on `close_turn`, so all of its git calls share this long.
pub const CLOSE_BUDGET: Duration = Duration::from_secs(5);

/// Each git call's limit.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Any value disables turn snapshots.
pub const NO_SNAPSHOT_ENV: &str = "OVERBRIDGE_NO_TURN_SNAPSHOT";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Seed {
    /// `git read-tree HEAD`: no cached stat data, so `add -A` hashes every tracked file.
    Head,
    /// A copy of the worktree's index: its stat data lets `add -A` skip unchanged files, for the same tree. An
    /// unreadable
    /// copy falls back to `Head`.
    #[default]
    Index,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub budget: Duration,
    pub git_timeout: Duration,
    pub close_budget: Duration,
    pub disabled: bool,
    pub seed: Seed,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            budget: SNAPSHOT_BUDGET,
            git_timeout: GIT_TIMEOUT,
            close_budget: CLOSE_BUDGET,
            disabled: false,
            seed: Seed::default(),
        }
    }
}

impl Options {
    /// Reads `OVERBRIDGE_NO_TURN_SNAPSHOT`.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            disabled: std::env::var_os(NO_SNAPSHOT_ENV).is_some_and(|value| !value.is_empty()),
            ..Self::default()
        }
    }
}

/// How long the next git call may take: its own limit, cut short by a shared deadline.
#[derive(Debug, Clone, Copy)]
struct Limit {
    call: Duration,
    deadline: Option<Instant>,
}

impl Limit {
    const fn each(call: Duration) -> Self {
        Self {
            call,
            deadline: None,
        }
    }

    fn next(self) -> Duration {
        self.deadline.map_or(self.call, |deadline| {
            self.call
                .min(deadline.saturating_duration_since(Instant::now()))
        })
    }

    fn spent(self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }
}

fn after(wait: Duration) -> Instant {
    Instant::now()
        .checked_add(wait)
        .unwrap_or_else(Instant::now)
}

#[must_use]
pub fn turn_snapshot_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("turn").join(format!("{ws}.json"))
}

/// Any `git ls-files -v` tag other than `H`: assume-unchanged, skip-worktree or fsmonitor-valid.
fn has_flagged_entries(dir: &Path, index: &Path, limit: Limit) -> bool {
    run(dir, &["ls-files", "-v"], Some(index), limit.next())
        .is_none_or(|listing| listing.lines().any(|line| !line.starts_with("H ")))
}

/// Keeps the index's mtime: git re-reads files written since, and a newer mtime would hide an edit that kept its size.
fn copy_index(from: &Path, to: &Path) -> io::Result<()> {
    let written = fs::metadata(from)?.modified()?;
    fs::copy(from, to)?;

    fs::File::options()
        .write(true)
        .open(to)?
        .set_modified(written)
}

fn seeded(dir: &Path, index: &Path, seed: Seed, limit: Limit) {
    if seed == Seed::Index {
        let own = ob_fs::git_index_path(dir).or_else(|| {
            run_trim(
                dir,
                &["rev-parse", "--path-format=absolute", "--git-path", "index"],
                None,
                limit.next(),
            )
            .map(PathBuf::from)
        });

        // `add -A` trusts stat data of assume-unchanged and skip-worktree entries and misses their edits.
        let copied = own.is_some_and(|path| copy_index(&path, index).is_ok());

        if copied && !has_flagged_entries(dir, index, limit) {
            return;
        }

        fs::remove_file(index).unwrap_or_default();
    }

    // No commit yet: start from an empty index.
    run(dir, &["read-tree", "HEAD"], Some(index), limit.next());
}

fn tree_of(dir: &Path, tmp: &Path, seed: Seed, limit: Limit) -> Option<String> {
    let index = tmp.join("index");
    fs::remove_file(&index).unwrap_or_default();
    seeded(dir, &index, seed, limit);
    run(dir, &["add", "-A", "--", "."], Some(&index), limit.next())?;

    run_trim(dir, &["write-tree"], Some(&index), limit.next()).filter(|text| !text.is_empty())
}

/// The tree of `dir`'s worktree now, untracked files included; `None` when git fails.
#[must_use]
pub fn worktree_tree(dir: &Path, options: &Options) -> Option<String> {
    tree_within(dir, options.seed, Limit::each(options.git_timeout))
}

fn tree_within(dir: &Path, seed: Seed, limit: Limit) -> Option<String> {
    let tmp = tempfile::Builder::new()
        .prefix("overbridge-turn-")
        .tempdir()
        .ok()?;

    tree_of(dir, tmp.path(), seed, limit).or_else(|| {
        (seed == Seed::Index && !limit.spent())
            .then(|| tree_of(dir, tmp.path(), Seed::Head, limit))
            .flatten()
    })
}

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

/// Repos where git fails are left out, and none starts past `until`.
fn trees_now(ws_dir: &Path, repos: &[String], seed: Seed, until: Instant, limit: Limit) -> Trees {
    let mut found = Trees::new();

    for repo in repos {
        if Instant::now() > until {
            break;
        }

        if let Some(tree) = tree_within(&ws_dir.join(repo), seed, limit) {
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

/// `started` is (epoch ms, prompt). Repos where git fails are left out, so a turn diff never guesses.
///
/// # Errors
///
/// The old snapshot cannot be removed, or the snapshot or ring cannot be written.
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

    let trees = trees_now(
        ws_dir,
        &workspace_repos(ws_dir),
        options.seed,
        after(options.budget),
        Limit::each(options.git_timeout),
    );

    // Nothing recorded: drop the last turn's start so the turn view never diffs from the wrong point.
    if trees.is_empty() {
        return remove(&file);
    }

    let mut doc = Map::new();
    doc.insert("at".to_owned(), Value::from(now_ms));
    doc.insert("trees".to_owned(), trees_value(&trees));
    fs::create_dir_all(meta.join("turn"))?;
    write_atomic(&file, Value::Object(doc).to_string().as_bytes(), None)?;

    // An interrupted turn fired no Stop: it ended where this one begins.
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

/// Records each repo's tree as the newest turn's end, so its panel diffs exactly start to end.
///
/// # Errors
///
/// The ring or a cached diff cannot be written.
pub fn close_turn(meta: &Path, ws_dir: &Path, ws: &str, options: &Options) -> io::Result<()> {
    if options.disabled {
        return Ok(());
    }

    let ring = ring::read(meta, ws);
    let Some(last) = ring.last().filter(|text| text.end.is_none()) else {
        return Ok(());
    };
    let until = after(options.close_budget);
    let limit = Limit {
        call: options.git_timeout,
        deadline: Some(until),
    };
    let repos: Vec<String> = last.start.iter().map(|(rule, _)| rule.clone()).collect();
    let end = trees_now(ws_dir, &repos, options.seed, until, limit);

    // A repo the deadline cut off would drop out of a closed turn for good; the next prompt ends it with all of them.
    if end.is_empty() || (limit.spent() && end.len() < repos.len()) {
        return Ok(());
    }

    // Past the budget the panel and viewer run git themselves.
    let listed = turn_files(ws_dir, &last.start, &end, limit);
    let files = (!limit.spent()).then_some(listed);

    let ended_at = ms_float(crate::now_ms());

    ring::write(
        meta,
        ws,
        &end_turn(
            &ring,
            &end,
            &EndExtra {
                ended_at: Some(ended_at),
                files,
            },
        ),
    )?;

    if limit.spent() {
        return Ok(());
    }

    precompute_diffs(meta, ws_dir, &last.start, &end, limit);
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

/// Regex `^(\d+|-)\t(\d+|-)\t(.+)$` over one `--numstat` line.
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

/// Largest change first; a repo where git fails adds none.
fn turn_files(ws_dir: &Path, start: &Trees, end: &Trees, limit: Limit) -> Vec<TurnFile> {
    let mut out = Vec::new();

    for (repo, base, target) in changed(start, end) {
        let args = [
            "-c",
            "core.quotepath=off",
            "diff",
            "--numstat",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            &base,
            &target,
            "--",
        ];

        let Some(text) = run_trim(&ws_dir.join(&repo), &args, None, limit.next()) else {
            continue;
        };

        for line in text.split('\0') {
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

/// Keeps the raw diffs for the viewer, so the turn panel moves between turns without running git.
fn precompute_diffs(meta: &Path, ws_dir: &Path, start: &Trees, end: &Trees, limit: Limit) {
    for (repo, base, target) in changed(start, end) {
        let args = focused_diff_args(MIN_CONTEXT, &base, Some(&target));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();

        if let Some(raw) = run(&ws_dir.join(&repo), &args, None, limit.next()) {
            write_cached_diff(meta, &base, &target, MIN_CONTEXT, &raw);
        }
    }
}

/// The turn start in `<meta>/turn/<ws>.json`; `None` when none was taken.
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
