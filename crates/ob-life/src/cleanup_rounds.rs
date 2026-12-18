//! How `cleanup` reads GitHub without waiting on every PR in turn (`src/cleanup-rounds.ts` and `cachedExec` of `src/cleanup-gather.ts`).
//!
//! The scan is synchronous, so a `gh` read it lacks is recorded and answered as a failure, the recorded reads run in a pool, and the
//! scan repeats until a pass lacks none. A PR read is kept in a file for a while, so a scan right after another costs git reads only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::config::Cleanup;

use ob_spawn::capture;
use ob_units::Millis;
use serde_json::{Map, Value, json};

/// What one command printed, and whether it exited 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ran {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The read has not been made yet: the pass that asked is incomplete and runs again.
    pub(crate) pending: bool,
}

impl Ran {
    pub(crate) fn ok(stdout: &str) -> Self {
        Self {
            ok: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
            pending: false,
        }
    }

    pub(crate) fn failed(stderr: &str) -> Self {
        Self {
            ok: false,
            stdout: String::new(),
            stderr: stderr.to_owned(),
            pending: false,
        }
    }

    fn pending() -> Self {
        Self {
            pending: true,
            ..Self::failed("read pending")
        }
    }
}

/// What a scan reads through: git, `gh` and the item tracker's CLI, each in a folder.
pub(crate) trait Exec {
    fn run(&self, cmd: &[&str], cwd: &Path) -> Ran;
}

/// A command run for real; it may be called from several threads.
pub(crate) trait Runner: Sync {
    fn run(&self, cmd: &[&str], cwd: &Path) -> Ran;
}

/// The limits of a cleanup scan: the root `config.yml`'s `cleanup` block over these defaults (the values the TypeScript scan hard-coded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limits {
    /// How long a `gh` read may run before it is killed and read as failed (`cleanup.gh-seconds`).
    pub(crate) gh: Duration,
    /// How long any other read, a fetch included, may run (`cleanup.git-seconds`).
    pub(crate) git: Duration,
    /// A PR read stays valid this long when a scan saved it (`cleanup.fact-ttl-seconds`).
    pub(crate) fact_ttl_ms: u64,
    /// A merged read nobody has asked for in this long is dropped when the file is saved (`cleanup.immutable-max-age-days`).
    pub(crate) immutable_max_age_ms: u64,
    /// How many `gh` reads run at once (`cleanup.concurrency`).
    pub(crate) concurrency: usize,
    /// A scan reads a PR, then the PRs searched for its item, then each hit; more passes than this stop the scan (`cleanup.max-rounds`).
    pub(crate) max_rounds: usize,
    /// PRs searched per work item (`cleanup.pr-search-limit`).
    pub(crate) pr_search_limit: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from_section(&Cleanup::default())
    }
}

impl Limits {
    /// The limits a `life.cleanup` section sets.
    pub(crate) fn from_section(section: &Cleanup) -> Self {
        let count = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
        let millis = |value: ob_units::Duration| u64::from(Millis::from(value));

        Self {
            gh: Duration::from_millis(millis(section.gh_timeout)),
            git: Duration::from_millis(millis(section.git_timeout)),
            fact_ttl_ms: millis(section.fact_ttl),
            immutable_max_age_ms: millis(section.immutable_max_age),
            concurrency: count(section.concurrency),
            max_rounds: count(section.max_rounds),
            pr_search_limit: count(section.pr_search_limit),
        }
    }
}

/// The processes themselves, with the `PATH` the command was given.
pub(crate) struct Processes {
    pub(crate) path: Option<String>,
    pub(crate) limits: Limits,
}

impl Runner for Processes {
    fn run(&self, cmd: &[&str], cwd: &Path) -> Ran {
        let Some((program, args)) = cmd.split_first() else {
            return Ran::failed("no command");
        };
        let limit = if *program == "gh" {
            self.limits.gh
        } else {
            self.limits.git
        };
        let mut command = std::process::Command::new(program);
        command.args(args).current_dir(cwd);

        if let Some(path) = &self.path {
            command.env("PATH", path);
        }

        match capture(&mut command, limit) {
            Ok(done) => Ran {
                ok: done.success,
                stdout: done.stdout,
                stderr: done.stderr,
                pending: false,
            },
            Err(why) if why.kind() == std::io::ErrorKind::TimedOut => {
                Ran::failed(&format!("{program} timed out after {}s", limit.as_secs()))
            }
            Err(why) => Ran::failed(&why.to_string()),
        }
    }
}

/// One saved PR read. `immutable` marks a merged PR, whose reads can never change, so it never expires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) at: u64,
    pub(crate) stdout: String,
    pub(crate) immutable: bool,
    /// A failed read of a commit's PRs, kept for the TTL.
    pub(crate) failed: bool,
}

pub(crate) type Store = HashMap<String, Entry>;

/// The PR reads a previous scan saved; a missing or unreadable file is an empty cache.
pub(crate) fn load_facts(file: &Path) -> Store {
    let saved: Option<Value> = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    let Some(Value::Object(entries)) = saved else {
        return Store::new();
    };

    entries
        .iter()
        .filter_map(|(key, value)| {
            let at = value.get("at").and_then(Value::as_u64)?;
            let stdout = value.get("stdout").and_then(Value::as_str)?;
            let flag = |name: &str| value.get(name).and_then(Value::as_bool) == Some(true);

            Some((
                key.clone(),
                Entry {
                    at,
                    stdout: stdout.to_owned(),
                    immutable: flag("immutable"),
                    failed: flag("failed"),
                },
            ))
        })
        .collect()
}

/// Save the reads that can still be reused (merged ones for 30 days, the rest until their TTL runs out); a failure to save is a line to log.
pub(crate) fn save_facts(
    store: &Store,
    now: u64,
    file: &Path,
    limits: &Limits,
) -> Result<(), ReadError> {
    let mut live: Vec<(&String, &Entry)> = store
        .iter()
        .filter(|(_key, entry)| {
            now.saturating_sub(entry.at)
                < if entry.immutable {
                    limits.immutable_max_age_ms
                } else {
                    limits.fact_ttl_ms
                }
        })
        .collect();
    live.sort_by(|left, right| left.0.cmp(right.0));
    let mut out = Map::new();

    for (key, entry) in live {
        let mut saved = Map::new();
        saved.insert("at".to_owned(), json!(entry.at));
        saved.insert("stdout".to_owned(), json!(entry.stdout));
        saved.insert("immutable".to_owned(), json!(entry.immutable));

        if entry.failed {
            saved.insert("failed".to_owned(), json!(true));
        }
        out.insert(key.clone(), Value::Object(saved));
    }
    let text = serde_json::to_string_pretty(&Value::Object(out))
        .map_err(|fault| ReadError::new(fault.to_string()))?;

    ob_fs::write_atomic(file, format!("{text}\n").as_bytes())
        .map_err(|fault| ReadError::new(fault.to_string()))
}

/// `gh api` path of a PR read: `pulls`, one PR of them, or a search, with `api` the third word.
fn api_of<'cmd>(cmd: &[&'cmd str]) -> Option<&'cmd str> {
    (cmd.first() == Some(&"gh") && cmd.get(1) == Some(&"api")).then(|| cmd.get(2).copied())?
}

fn digits_after<'text>(text: &'text str, marker: &str) -> Option<&'text str> {
    let (_before, tail) = text.rsplit_once(marker)?;

    (!tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit())).then_some(tail)
}

/// `…/pulls/<n>` or `…/pulls?head=…`: the read of one PR or of a branch's PRs.
fn is_pr_lookup(api: &str) -> bool {
    digits_after(api, "/pulls/").is_some() || api.contains("/pulls?head=")
}

/// The `gh` reads that name a PR's state; nothing else is cached (git facts always come straight from git).
fn is_pr_read(cmd: &[&str]) -> bool {
    let word = |at: usize| cmd.get(at).copied();

    if cmd.first() != Some(&"gh") {
        return false;
    }

    match word(1) {
        Some("pr") => matches!(word(2), Some("view" | "list")),
        Some("issue") => word(2) == Some("view"),
        Some("api") => word(2).is_some_and(|api| {
            api.ends_with("/pulls") || is_pr_lookup(api) || api.starts_with("search/issues?")
        }),
        _ => false,
    }
}

fn is_commit_pulls(cmd: &[&str]) -> bool {
    api_of(cmd).is_some_and(|api| {
        api.strip_suffix("/pulls")
            .and_then(|head| head.rsplit_once("/commits/"))
            .is_some_and(|(_repo, sha)| {
                !sha.is_empty()
                    && sha
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
    })
}

/// A read of one PR that is merged, or of the PRs holding a commit when one is merged: a merged PR never changes.
fn is_merged_read(cmd: &[&str], stdout: &str) -> bool {
    let Some(api) = api_of(cmd) else {
        return false;
    };

    if digits_after(api, "/pulls/").is_none() && !is_commit_pulls(cmd) {
        return false;
    }
    let merged = |pr: &Value| {
        pr.get("merged_at")
            .is_some_and(|at| !at.is_null() && at != "")
    };

    match serde_json::from_str::<Value>(stdout) {
        Ok(Value::Array(prs)) => prs.iter().any(merged),
        Ok(other) => merged(&other),
        Err(_unreadable) => false,
    }
}

/// An `Exec` that answers a PR read from `store` while it is under `ttl`, and keeps what it reads.
///
/// A failed read is never cached or served stale, except a commit GitHub does not know (never pushed), which answers 422 every time.
pub(crate) struct Cached<'cache> {
    pub(crate) inner: &'cache dyn Exec,
    pub(crate) store: &'cache RefCell<Store>,
    pub(crate) now: u64,
    pub(crate) ttl: u64,
}

impl Exec for Cached<'_> {
    fn run(&self, cmd: &[&str], cwd: &Path) -> Ran {
        if !is_pr_read(cmd) {
            return self.inner.run(cmd, cwd);
        }
        let key = format!("{}\0{}", cwd.display(), cmd.join(" "));
        let hit = self.store.borrow().get(&key).cloned();

        if let Some(entry) = hit
            && (entry.immutable || self.now.saturating_sub(entry.at) < self.ttl)
        {
            return if entry.failed {
                Ran::failed("an earlier read of this failed")
            } else {
                Ran::ok(&entry.stdout)
            };
        }
        let ran = self.inner.run(cmd, cwd);

        // a read that was only recorded for later says nothing about the answer
        if ran.pending {
            return ran;
        }
        let mut store = self.store.borrow_mut();

        if ran.ok {
            store
                .retain(|_key, kept| kept.immutable || self.now.saturating_sub(kept.at) < self.ttl);
            store.insert(
                key,
                Entry {
                    at: self.now,
                    immutable: is_merged_read(cmd, &ran.stdout),
                    stdout: ran.stdout.clone(),
                    failed: false,
                },
            );
        } else if is_commit_pulls(cmd) {
            store.insert(
                key,
                Entry {
                    at: self.now,
                    stdout: String::new(),
                    immutable: false,
                    failed: true,
                },
            );
        }

        ran
    }
}

/// A recorded read: its key, words and folder.
struct Missed {
    cmd: Vec<String>,
    cwd: PathBuf,
}

/// The inner layer of a scan: git runs now and is remembered, a `gh` read is answered if an earlier pass made it, else recorded.
struct Recorder<'run> {
    runner: &'run dyn Runner,
    answered: RefCell<HashMap<String, Ran>>,
    memo: RefCell<HashMap<String, Ran>>,
    missed: RefCell<Vec<(String, Missed)>>,
    looking_up: RefCell<HashSet<PathBuf>>,
}

impl Exec for Recorder<'_> {
    fn run(&self, cmd: &[&str], cwd: &Path) -> Ran {
        let key = format!("{}\0{}", cwd.display(), cmd.join(" "));

        if cmd.first() != Some(&"gh") {
            if let Some(seen) = self.memo.borrow().get(&key) {
                return seen.clone();
            }
            let ran = self.runner.run(cmd, cwd);
            self.memo.borrow_mut().insert(key, ran.clone());

            return ran;
        }

        if let Some(known) = self.answered.borrow().get(&key) {
            return known.clone();
        }
        let api = api_of(cmd).unwrap_or_default();

        // a search is only issued when its workspace's PR is not merged, which the PR read decides: wait for it
        if api.starts_with("search/") && self.looking_up.borrow().contains(cwd) {
            return Ran::pending();
        }

        if is_pr_lookup(api) {
            self.looking_up.borrow_mut().insert(cwd.to_path_buf());
        }
        let mut missed = self.missed.borrow_mut();

        if !missed.iter().any(|(held, _read)| *held == key) {
            missed.push((
                key,
                Missed {
                    cmd: cmd.iter().map(|word| (*word).to_owned()).collect(),
                    cwd: cwd.to_path_buf(),
                },
            ));
        }

        Ran::pending()
    }
}

/// Why a read could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReadError {
    pub(crate) why: String,
}

impl ReadError {
    pub(crate) fn new(why: impl Into<String>) -> Self {
        Self { why: why.into() }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.why)
    }
}

/// What a scan answered, and what it cost.
#[derive(Debug)]
pub(crate) struct Rounds<Found> {
    pub(crate) result: Found,
    /// Scan passes made.
    pub(crate) passes: usize,
    /// `gh` reads that went to the network.
    pub(crate) fetched: usize,
    /// Reads the last pass still lacked: above 0 only at the pass limit, where their workspaces read as failures.
    pub(crate) unanswered: usize,
}

/// Where the scan's PR reads are kept.
pub(crate) struct Facts<'store> {
    pub(crate) store: &'store RefCell<Store>,
    pub(crate) now: u64,
    pub(crate) ttl: u64,
    pub(crate) limits: Limits,
}

/// Take reads off the list until it is empty, answering each into `done`.
fn work(
    runner: &dyn Runner,
    reads: &[(String, Missed)],
    next: &AtomicUsize,
    done: &Mutex<Vec<(String, Ran)>>,
) {
    while let Some((key, read)) = reads.get(next.fetch_add(1, Ordering::SeqCst)) {
        let words: Vec<&str> = read.cmd.iter().map(String::as_str).collect();
        let ran = runner.run(&words, &read.cwd);

        if let Ok(mut held) = done.lock() {
            held.push((key.clone(), ran));
        }
    }
}

/// Run `reads`, at most `concurrency` at a time.
fn pool(runner: &dyn Runner, reads: &[(String, Missed)], concurrency: usize) -> Vec<(String, Ran)> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());

    std::thread::scope(|scope| {
        for _worker in 0..concurrency.min(reads.len()) {
            scope.spawn(|| work(runner, reads, &next, &done));
        }
    });

    done.into_inner().unwrap_or_default()
}

/// Scan until a pass lacks no `gh` read (or `max_rounds` passes were made); `scan` reads through the exec it is given.
pub(crate) fn scan_in_rounds<Found>(
    runner: &dyn Runner,
    facts: &Facts<'_>,
    mut scan: impl FnMut(&dyn Exec) -> Found,
) -> Rounds<Found> {
    let recorder = Recorder {
        runner,
        answered: RefCell::new(HashMap::new()),
        memo: RefCell::new(HashMap::new()),
        missed: RefCell::new(Vec::new()),
        looking_up: RefCell::new(HashSet::new()),
    };
    let exec = Cached {
        inner: &recorder,
        store: facts.store,
        now: facts.now,
        ttl: facts.ttl,
    };
    let mut fetched = 0_usize;

    let mut round = 0_usize;

    loop {
        round = round.saturating_add(1);
        recorder.missed.borrow_mut().clear();
        recorder.looking_up.borrow_mut().clear();
        let result = scan(&exec);
        let missed = std::mem::take(&mut *recorder.missed.borrow_mut());

        if missed.is_empty() || round >= facts.limits.max_rounds {
            return Rounds {
                result,
                passes: round,
                fetched,
                unanswered: missed.len(),
            };
        }
        fetched = fetched.saturating_add(missed.len());
        recorder
            .answered
            .borrow_mut()
            .extend(pool(runner, &missed, facts.limits.concurrency));
    }
}

#[cfg(test)]
mod tests {

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    /// Answers each read from a table and counts how many it was asked.
    struct Table {
        asked: AtomicUsize,
        answers: Vec<(&'static str, Ran)>,
    }

    impl Table {
        fn answer(&self, cmd: &[&str]) -> Ran {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let line = cmd.join(" ");

            self.answers
                .iter()
                .find(|(prefix, _ran)| line.starts_with(prefix))
                .map_or_else(|| Ran::failed("no such read"), |(_prefix, ran)| ran.clone())
        }
    }

    impl Exec for Table {
        fn run(&self, cmd: &[&str], _cwd: &Path) -> Ran {
            self.answer(cmd)
        }
    }

    impl Runner for Table {
        fn run(&self, cmd: &[&str], _cwd: &Path) -> Ran {
            self.answer(cmd)
        }
    }

    #[rstest]
    #[case::pr_view(&["gh", "pr", "view", "5"], true)]
    #[case::issue_view(&["gh", "issue", "view", "5"], true)]
    #[case::one_pull(&["gh", "api", "repos/{owner}/{repo}/pulls/12"], true)]
    #[case::branch_pulls(&["gh", "api", "repos/{owner}/{repo}/pulls?head={owner}:x&state=all"], true)]
    #[case::search(&["gh", "api", "search/issues?q=a"], true)]
    #[case::commit_pulls(&["gh", "api", "repos/{owner}/{repo}/commits/ab12/pulls"], true)]
    #[case::repo_view(&["gh", "repo", "view"], false)]
    #[case::git(&["git", "status"], false)]
    fn only_pr_reads_are_kept(#[case] cmd: &[&str], #[case] want: bool) {
        assert_eq!(is_pr_read(cmd), want);
    }

    #[test]
    fn a_hit_under_the_ttl_is_not_read_again() {
        let table = Table {
            asked: AtomicUsize::new(0),
            answers: vec![("gh pr view", Ran::ok("{}"))],
        };
        let store = RefCell::new(Store::new());
        let cached = Cached {
            inner: &table,
            store: &store,
            now: 1_000,
            ttl: 100,
        };

        cached.run(&["gh", "pr", "view", "1"], Path::new("/w"));
        cached.run(&["gh", "pr", "view", "1"], Path::new("/w"));
        assert_eq!(table.asked.load(Ordering::SeqCst), 1);

        let later = Cached {
            now: 1_100,
            ..cached
        };
        later.run(&["gh", "pr", "view", "1"], Path::new("/w"));
        assert_eq!(table.asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_merged_pr_never_expires() {
        let table = Table {
            asked: AtomicUsize::new(0),
            answers: vec![("gh api", Ran::ok(r#"{"merged_at":"2026-01-01T00:00:00Z"}"#))],
        };
        let store = RefCell::new(Store::new());
        let read = ["gh", "api", "repos/{owner}/{repo}/pulls/5"];

        Cached {
            inner: &table,
            store: &store,
            now: 0,
            ttl: 10,
        }
        .run(&read, Path::new("/w"));
        Cached {
            inner: &table,
            store: &store,
            now: 1_000_000,
            ttl: 10,
        }
        .run(&read, Path::new("/w"));
        assert_eq!(table.asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_read_is_asked_again() {
        let table = Table {
            asked: AtomicUsize::new(0),
            answers: Vec::new(),
        };
        let store = RefCell::new(Store::new());
        let cached = Cached {
            inner: &table,
            store: &store,
            now: 0,
            ttl: 100,
        };

        cached.run(&["gh", "pr", "view", "1"], Path::new("/w"));
        cached.run(&["gh", "pr", "view", "1"], Path::new("/w"));
        assert_eq!(table.asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_scan_repeats_until_every_read_is_answered() {
        let table = Table {
            asked: AtomicUsize::new(0),
            answers: vec![
                ("gh api repos/{owner}/{repo}/pulls/1", Ran::ok("one")),
                ("gh api repos/{owner}/{repo}/pulls/2", Ran::ok("two")),
            ],
        };
        let store = RefCell::new(Store::new());
        let facts = Facts {
            store: &store,
            now: 0,
            ttl: 100,
            limits: Limits::default(),
        };
        let found = scan_in_rounds(&table, &facts, |exec| {
            ["1", "2"]
                .map(|number| {
                    exec.run(
                        &[
                            "gh",
                            "api",
                            &format!("repos/{{owner}}/{{repo}}/pulls/{number}"),
                        ],
                        Path::new("/w"),
                    )
                    .stdout
                })
                .join(",")
        });

        assert_eq!(
            (
                found.result.as_str(),
                found.passes,
                found.fetched,
                found.unanswered
            ),
            ("one,two", 2, 2, 0)
        );
    }

    #[test]
    fn a_search_waits_for_the_pr_read_of_its_folder() {
        let table = Table {
            asked: AtomicUsize::new(0),
            answers: vec![
                ("gh api repos/{owner}/{repo}/pulls?head=", Ran::ok("[]")),
                ("gh api search/issues", Ran::ok("{}")),
            ],
        };
        let store = RefCell::new(Store::new());
        let facts = Facts {
            store: &store,
            now: 0,
            ttl: 100,
            limits: Limits::default(),
        };
        let found = scan_in_rounds(&table, &facts, |exec| {
            let cwd = Path::new("/w");
            exec.run(
                &[
                    "gh",
                    "api",
                    "repos/{owner}/{repo}/pulls?head={owner}:x&state=all",
                ],
                cwd,
            );
            exec.run(&["gh", "api", "search/issues?q=x"], cwd).ok
        });

        // the first pass reads the PRs only; the search is issued in the second
        assert_eq!((found.result, found.passes, found.fetched), (true, 3, 2));
    }

    #[test]
    fn saved_reads_survive_a_reload_until_they_expire() {
        let dir = tempfile::tempdir().expect("tmp");
        let file = dir.path().join("facts.json");
        let mut store = Store::new();
        store.insert(
            "k".to_owned(),
            Entry {
                at: 1_000,
                stdout: "x".to_owned(),
                immutable: false,
                failed: false,
            },
        );
        store.insert(
            "old".to_owned(),
            Entry {
                at: 1,
                stdout: "y".to_owned(),
                immutable: false,
                failed: false,
            },
        );

        save_facts(
            &store,
            1_000 + Limits::default().fact_ttl_ms - 1,
            &file,
            &Limits::default(),
        )
        .expect("saved");
        let loaded = load_facts(&file);

        assert_eq!(loaded.keys().collect::<Vec<_>>(), vec!["k"]);
        assert_eq!(
            loaded.get("k").map(|entry| entry.stdout.as_str()),
            Some("x")
        );
    }
}
