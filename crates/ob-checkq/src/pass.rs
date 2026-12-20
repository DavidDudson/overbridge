//! `src/check-pass.ts`: pass and failure stores, tree and input stamps, replay lines and output tails.
//!
//! `check-passes.json` and `check-failures.json` are byte-compatible with the TypeScript ones: the same keys in the same
//! order, one compact JSON line, written to a temp file and renamed. Git reads sit behind [`Worktree`] so the stamps
//! stay pure. A store keeps the order of its file (a JS object's insertion order), oldest entry first.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_shellview::js;
use serde::Serialize;
use serde::ser::{SerializeMap as _, Serializer};
use serde_json::Value;

use crate::config::Cache;
use crate::num::whole_i64;
use sha2::{Digest as _, Sha256};

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with hands the field by reference; the signature is fixed"
)]
fn ser_number<Source: Serializer>(
    value: &f64,
    string: Source,
) -> Result<Source::Ok, Source::Error> {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        string.serialize_i64(whole_i64(*value))
    } else {
        string.serialize_f64(*value)
    }
}

/// The tree (or stamp) a command last passed on, and when.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pass {
    pub tree: String,
    #[serde(rename = "atMs", serialize_with = "ser_number")]
    pub at_ms: f64,
}

/// A failed run: the stamp it failed on and the tail of its output.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    pub tree: String,
    #[serde(rename = "atMs", serialize_with = "ser_number")]
    pub at_ms: f64,
    pub exit: i64,
    /// The last lines the run printed.
    pub tail: String,
}

/// Entries by key in file order, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store<Elem>(Vec<(String, Elem)>);

pub type Passes = Store<Pass>;
pub type FailureStore = Store<Failure>;

impl<Elem> Default for Store<Elem> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<Elem> Store<Elem> {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Elem> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, val)| val)
    }

    #[must_use]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    /// `key` set to `value` (or dropped, for none) at the end, the oldest entries dropped past `kept`.
    fn replaced(self, key: &str, value: Option<Elem>, kept: usize) -> Self {
        let mut entries: Vec<(String, Elem)> =
            self.0.into_iter().filter(|(name, _)| name != key).collect();
        entries.extend(value.map(|val| (key.to_owned(), val)));
        entries.drain(..entries.len().saturating_sub(kept));
        Self(entries)
    }
}

impl<Elem: Serialize> Serialize for Store<Elem> {
    fn serialize<Source: Serializer>(&self, string: Source) -> Result<Source::Ok, Source::Error> {
        let mut map = string.serialize_map(Some(self.0.len()))?;

        for (name, val) in &self.0 {
            map.serialize_entry(name, val)?;
        }

        map.end()
    }
}

fn cmp_utf16(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

pub(crate) fn json<Elem: Serialize>(value: &Elem) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[must_use]
pub fn passes_file(meta: &Path) -> PathBuf {
    meta.join("check-passes.json")
}

#[must_use]
pub fn failures_file(meta: &Path) -> PathBuf {
    meta.join("check-failures.json")
}

fn whole_number(val: &Value) -> Option<i64> {
    val.as_i64().or_else(|| {
        val.as_f64()
            .filter(|func| func.fract() == 0.0 && func.abs() < 9.0e15)
            .map(whole_i64)
    })
}

fn parse_pass(val: &Value) -> Option<Pass> {
    Some(Pass {
        tree: val.get("tree")?.as_str()?.to_owned(),
        at_ms: val.get("atMs")?.as_f64()?,
    })
}

fn parse_failure(val: &Value) -> Option<Failure> {
    Some(Failure {
        tree: val.get("tree")?.as_str()?.to_owned(),
        at_ms: val.get("atMs")?.as_f64()?,
        exit: whole_number(val.get("exit")?)?,
        tail: val.get("tail")?.as_str()?.to_owned(),
    })
}

/// The entries of the object in `file` that `parse` accepts; empty when it is missing, not an object or unreadable,
/// since a lost entry only costs a rerun.
fn read_store<Elem>(file: &Path, parse: fn(&Value) -> Option<Elem>) -> Store<Elem> {
    let parsed = std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_str::<Value>(&String::from_utf8_lossy(&bytes)).ok());

    let Some(Value::Object(map)) = parsed else {
        return Store::default();
    };

    Store(
        map.into_iter()
            .filter_map(|(name, val)| parse(&val).map(|item| (name, item)))
            .collect(),
    )
}

/// The store in `meta`; empty when missing or unreadable, since a lost pass only costs a rerun.
pub fn read_passes(meta: &Path) -> Passes {
    read_store(&passes_file(meta), parse_pass)
}

/// The failure store in `meta`; empty when missing or unreadable, since a lost failure only costs a rerun.
pub fn read_failures(meta: &Path) -> FailureStore {
    read_store(&failures_file(meta), parse_failure)
}

/// Write `text` to `file` through a temp file and a rename; `private` creates it as `0600`.
fn write_atomic(file: &Path, text: &str, private: bool) -> std::io::Result<()> {
    if private {
        ob_fs::write_atomic_mode(file, text.as_bytes(), 0o600)
    } else {
        ob_fs::write_atomic(file, text.as_bytes())
    }
    .map_err(Into::into)
}

/// The store key: repo, execution directory and a digest of the complete command (never the raw command, and never truncated).
#[must_use]
pub fn entry_key(repo: &str, dir: &str, command: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(json(&[repo, dir, command]).as_bytes())
    )
}

/// Whether a run that started on tree `before` may record a pass: it passed and the worktree did not change under it.
#[must_use]
pub fn should_record(code: i64, before: Option<&str>, after: Option<&str>) -> bool {
    code == 0 && before.is_some() && after == before
}

/// What a pass or failure record is about: the repo, the exact command and the repo-relative folder it ran from.
#[derive(Debug, Clone, Copy)]
pub struct Entry<'a> {
    pub repo: &'a str,
    pub command: &'a str,
    pub dir: &'a str,
}

impl Entry<'_> {
    fn key(&self) -> String {
        entry_key(self.repo, self.dir, self.command)
    }
}

/// Whether exactly `command` in `repo`, run from repo-relative `dir`, last passed on `tree`.
#[must_use]
pub fn passed_on(store: &Passes, repo: &str, command: &str, tree: &str, dir: &str) -> bool {
    store
        .get(&entry_key(repo, dir, command))
        .is_some_and(|pred| pred.tree == tree)
}

/// `store` with `command`'s pass on `tree` recorded, the oldest dropped past the cache limit.
#[must_use]
pub fn with_success(store: Passes, entry: Entry<'_>, pass: Pass, cache: &Cache) -> Passes {
    store.replaced(&entry.key(), Some(pass), cache.kept())
}

/// The one lock both stores change under, so two checks ending together lose no entry.
#[must_use]
pub(crate) fn store_lock(meta: &Path) -> PathBuf {
    meta.join("check-store.lock")
}

/// Take the store lock; none when it stays held, since a lost entry only costs a rerun.
fn lock_store(meta: &Path) -> Option<ob_fs::StateLock> {
    const WAIT: Duration = Duration::from_secs(5);
    const STALE_AFTER: Duration = Duration::from_secs(60);
    const POLL: Duration = Duration::from_millis(20);
    let policy = ob_fs::LockPolicy::new(WAIT, STALE_AFTER, POLL);

    ob_fs::StateLock::acquire(&store_lock(meta), policy, &ob_fs::SystemPace).ok()
}

/// Record a pass under the store lock, so two checks ending together lose no entry. Best effort, never panics.
pub fn record_success(meta: &Path, entry: Entry<'_>, pass: Pass, cache: &Cache) {
    let Some(_held) = lock_store(meta) else {
        return;
    };
    let store = with_success(read_passes(meta), entry, pass, cache);
    // best effort: a failed write only costs a rerun
    write_atomic(&passes_file(meta), &format!("{}\n", json(&store)), false).unwrap_or(());
}

/// The failure to replay for exactly `command` in `repo`, if it is younger than its kind's limit.
///
/// The command runs from repo-relative `dir` on `tree`; `stamp` is the tree and the current time. A passing rerun on the same stamp is a pass, which is answered before this is read.
#[must_use]
pub fn failed_on<'a>(
    store: &'a FailureStore,
    entry: Entry<'_>,
    stamp: &Pass,
    cache: &Cache,
) -> Option<&'a Failure> {
    let failure = store.get(&entry.key())?;
    let limit = cache.failure_max_age_ms(check_kind(entry.command) == "test");

    (failure.tree == stamp.tree
        && stamp.at_ms - failure.at_ms < limit
        && replayable_failure(failure.exit, &failure.tail, cache))
    .then_some(failure)
}

/// Exits that say nothing about the inputs: no turn in the queue (75), the time limit (124), a stall or kill (137) and any signal (128+).
#[must_use]
pub const fn cacheable_exit(code: i64) -> bool {
    code == 1 || code == 2
}

/// Whether `tail` matches one of the cache's network-failure patterns, ASCII-case-insensitively as a JS `/i` regex without `u` does.
#[must_use]
pub fn network_failure(tail: &str, cache: &Cache) -> bool {
    js::is_match(
        &js::re(&cache.network_failure_regex().to_ascii_lowercase(), ""),
        &tail.to_ascii_lowercase(),
    )
}

#[must_use]
pub fn replayable_failure(code: i64, tail: &str, cache: &Cache) -> bool {
    cacheable_exit(code) && !network_failure(tail, cache)
}

/// What a replayed failure was stamped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayScope {
    Tree,
    Inputs,
}

impl ReplayScope {
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Tree => "this exact tree",
            Self::Inputs => "these exact inputs",
        }
    }
}

#[must_use]
pub fn replay_line(exit: i64, age_ms: f64, scope: ReplayScope, command: &str) -> String {
    let minutes = whole_i64((age_ms / 60_000.0 + 0.5).floor().max(0.0));

    format!(
        "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit {exit} {minutes} min ago on {}; ignored files and the environment are not compared: {command}",
        scope.text()
    )
}

/// `store` with the failure recorded, or, with `failure` none, the command's entry dropped.
#[must_use]
pub fn with_failure(
    store: FailureStore,
    entry: Entry<'_>,
    failure: Option<Failure>,
    cache: &Cache,
) -> FailureStore {
    store.replaced(&entry.key(), failure, cache.kept())
}

/// Record a failure (`failure`) or clear the command's entry (a pass), in a `0600` file. Best effort, never panics.
pub fn record_failure(meta: &Path, entry: Entry<'_>, failure: Option<Failure>, cache: &Cache) {
    let Some(_held) = lock_store(meta) else {
        return;
    };
    let store = read_failures(meta);

    if failure.is_none() && !store.contains_key(&entry.key()) {
        return;
    }

    let text = format!("{}\n", json(&with_failure(store, entry, failure, cache)));
    // best effort: a failed write only costs a rerun
    write_atomic(&failures_file(meta), &text, true).unwrap_or(());
}

/// What a failed check was, from its command by a rough word match: the class `history --by failures` shows.
#[must_use]
pub fn check_kind(command: &str) -> &'static str {
    let ch = command.to_lowercase();
    let has = |pattern: &str| js::is_match(&js::re(pattern, ""), &ch);

    if has(r"\b(?:tsc|typecheck|type-check|mypy|pyright|cargo check)\b") {
        "typecheck"
    } else if has(r"\b(?:lint|eslint|oxlint|biome|ruff|clippy|prettier|format|fmt)\b") {
        "lint"
    } else if has(r"\b(?:test|tests|vitest|jest|pytest|spec)\b") {
        "test"
    } else if has(r"\b(?:build|compile|bundle)\b") {
        "build"
    } else {
        "other"
    }
}

/// The kind of a failed run: what stopped it when it did not fail by itself (queue give-up, time limit, stall or signal), else the command's.
#[must_use]
pub fn failure_kind(code: i64, command: &str) -> &'static str {
    match code {
        75 => "queue",
        124 => "timeout",
        ch if ch >= 128 => "killed",
        _ => check_kind(command),
    }
}

/// The last line a failed check prints, for the hook's failure class.
#[must_use]
pub fn failure_marker(kind: &str, replayed: bool) -> String {
    format!(
        "overbridge check failed [{kind}{}]",
        if replayed { " unchanged" } else { "" }
    )
}

/// Whether a command may read a git ref (`--changed`, `--base`, `--since`, `--related`, an `origin/` word).
#[must_use]
pub fn reads_a_ref(command: &str) -> bool {
    js::is_match(
        &js::re(
            r"\borigin\/|--(?:changed|base|since|related)\b|=origin\b",
            "",
        ),
        command,
    )
}

fn strip_quotes(word: &str) -> &str {
    let word = word.strip_prefix(['\'', '"']).unwrap_or(word);
    word.strip_suffix(['\'', '"']).unwrap_or(word)
}

/// A word as the `--changed`, `--base` and `--since` flags see it.
enum RefFlag<'a> {
    NotAFlag,
    /// The flag alone: its value is the next word.
    Bare,
    /// `--flag=value`, the value possibly empty.
    Inline(&'a str),
}

fn ref_flag(word: &str) -> RefFlag<'_> {
    let Some(rest) = ["--changed", "--base", "--since"]
        .iter()
        .find_map(|flag| word.strip_prefix(flag))
    else {
        return RefFlag::NotAFlag;
    };

    if rest.is_empty() {
        RefFlag::Bare
    } else {
        rest.strip_prefix('=')
            .map_or(RefFlag::NotAFlag, RefFlag::Inline)
    }
}

/// The git refs a command names: `origin/x` words and the value of `--changed`, `--base` or `--since` (`=` or a space). Empty for none.
pub fn refs_in(command: &str) -> Vec<String> {
    let words: Vec<&str> = js::words(command).map(strip_quotes).collect();
    let mut refs: Vec<String> = Vec::new();

    for (idx, word) in words.iter().enumerate() {
        let flag = ref_flag(word);

        if !matches!(flag, RefFlag::NotAFlag) {
            let value = match flag {
                RefFlag::Inline(val) => Some(val),
                RefFlag::NotAFlag | RefFlag::Bare => words.get(idx.saturating_add(1)).copied(),
            }
            .map(strip_quotes);

            if let Some(val) = value.filter(|val| !val.is_empty() && !val.starts_with('-')) {
                refs.push(val.to_owned());
            }

            continue;
        }

        if let Some((_, rest)) = word.split_once("origin/")
            && word
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || "_./=-".contains(ch))
        {
            refs.push(format!("origin/{rest}"));
        }
    }

    refs.sort_by(|left, right| cmp_utf16(left, right));
    refs.dedup();
    refs
}

/// The stamp of a command that names git refs.
///
/// It is `tree` plus what each ref resolves to, so a moved ref (a fetch) is another stamp.
/// None, so no reuse, when the command names no ref (a ref flag with no ref) or a ref does not resolve. Call it only for a command matching [`reads_a_ref`].
pub fn ref_stamp(
    tree: &str,
    command: &str,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let refs = refs_in(command);

    if refs.is_empty() {
        return None;
    }

    let shas = refs
        .iter()
        .map(|res| resolve(res).map(|sha| format!("{res}={sha}")))
        .collect::<Option<Vec<_>>>()?;

    Some(format!(
        "{tree}+refs:{:x}",
        Sha256::digest(json(&shas).as_bytes())
    ))
}

/// What [`inputs_stamp`] reads: the repo's tracked and untracked (not ignored) paths, and one file's bytes (none when gone).
pub trait InputsDeps {
    fn list(&self) -> Vec<String>;
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}

/// The git and filesystem reads of a worktree.
///
/// `ls_files` is `git ls-files -z --cached --others --exclude-standard` run in `dir` (none when
/// it fails or its output is too large), and a file under `dir` (none when unreadable). The real one bounds the git call.
pub trait Worktree {
    fn ls_files(&self, dir: &str) -> Option<String>;
    fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>>;
}

/// The stamp of the files `globs` match.
///
/// It is a digest of the globs, then each matching path with its content digest, in path order.
/// None when nothing matches, since a misspelt glob would otherwise reuse a pass forever. `salt` goes into the digest: the pass store
/// is shared by every workspace, and a command's effect (an install) lives in its own worktree, so the worktree path is the salt.
pub fn inputs_stamp(globs: &[String], deps: &dyn InputsDeps, salt: &str) -> Option<String> {
    let matchers: Vec<glob::Glob> = globs
        .iter()
        .map(|guard| glob::Glob::new(strip_dot_slashes(guard)))
        .collect();

    let mut paths: Vec<String> = deps
        .list()
        .into_iter()
        .filter(|pred| matchers.iter().any(|msg| msg.is_match(pred)))
        .collect();
    paths.sort_by(|left, right| cmp_utf16(left, right));

    let mut hash = Sha256::new();
    hash.update(json(&(salt, globs)).as_bytes());
    let mut found = 0_usize;

    for path in &paths {
        let Some(bytes) = deps.read(path) else {
            continue;
        };

        found = found.saturating_add(1);
        hash.update(b"\0");
        hash.update(path.as_bytes());
        hash.update(b"\0");
        hash.update(Sha256::digest(&bytes));
    }

    (found > 0).then(|| format!("inputs:{:x}", hash.finalize()))
}

/// A leading `./` (repeated) never matches a git path.
fn strip_dot_slashes(mut glob: &str) -> &str {
    while let Some(rest) = glob.strip_prefix("./") {
        glob = rest;
    }

    glob
}

struct WorktreeDeps<'a> {
    dir: &'a str,
    paths: Vec<String>,
    git: &'a dyn Worktree,
}

impl InputsDeps for WorktreeDeps<'_> {
    fn list(&self) -> Vec<String> {
        self.paths.clone()
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.git.read(self.dir, path)
    }
}

/// [`inputs_stamp`] over a real worktree, salted with `dir`. A failed `git ls-files` gives none (no reuse).
pub fn worktree_inputs_stamp(dir: &str, globs: &[String], git: &dyn Worktree) -> Option<String> {
    let listing = git.ls_files(dir)?;
    let mut seen = HashSet::new();
    let paths = listing
        .split('\0')
        .filter(|pred| !pred.is_empty() && seen.insert(*pred))
        .map(str::to_owned)
        .collect();

    inputs_stamp(globs, &WorktreeDeps { dir, paths, git }, dir)
}

/// Bun's `Glob.match` over a whole path: `*` and `?` stay inside a segment, `**` as a whole segment crosses them (and may be
/// empty), `[...]` classes with `!` or `^` negation, `{a,b}` alternatives (nested), `\` escapes and a leading `!` that negates.
/// Dotfiles are matched like any other. A pattern with an unclosed `[` or `{` matches nothing.
pub(crate) mod glob {
    use ob_shellview::js;

    type Matcher = Box<dyn Fn(&str) -> bool>;

    pub(crate) struct Glob {
        matcher: Option<Matcher>,
        negate: bool,
    }

    impl Glob {
        pub(crate) fn new(glob: &str) -> Self {
            let chars: Vec<char> = glob.chars().collect();
            let bangs = chars.iter().take_while(|ch| **ch == '!').count();
            let mut parser = Parser {
                chars: chars.get(bangs..).unwrap_or_default(),
                at: 0,
            };
            let matcher = parser.sequence(0).map(|body| -> Matcher {
                let re = js::re(&format!("^(?:{body})$"), "su");
                Box::new(move |path: &str| js::is_match(&re, path))
            });

            Self {
                matcher,
                negate: bangs % 2 == 1,
            }
        }

        pub(crate) fn is_match(&self, path: &str) -> bool {
            self.matcher.as_ref().is_some_and(|msg| msg(path)) != self.negate
        }
    }

    fn literal(ch: char) -> String {
        if ch.is_ascii_alphanumeric() {
            ch.to_string()
        } else {
            format!("\\u{{{:x}}}", u32::from(ch))
        }
    }

    struct Parser<'a> {
        chars: &'a [char],
        at: usize,
    }

    impl Parser<'_> {
        const fn advance(&mut self, by: usize) {
            self.at = self.at.saturating_add(by);
        }

        fn peek(&self, offset: usize) -> Option<char> {
            self.chars.get(self.at.saturating_add(offset)).copied()
        }

        fn segment_start(&self, depth: usize) -> bool {
            self.at
                .checked_sub(1)
                .and_then(|pred| self.chars.get(pred))
                .is_none_or(|pred| *pred == '/' || (depth > 0 && matches!(pred, '{' | ',')))
        }

        /// The regex for the characters up to the end, or (inside braces) the next `,` or `}`.
        fn sequence(&mut self, depth: usize) -> Option<String> {
            let mut out = String::new();

            while let Some(ch) = self.peek(0).filter(|ch| !Self::closes(*ch, depth)) {
                out += &self.piece(ch, depth)?;
            }

            Some(out)
        }

        const fn closes(ch: char, depth: usize) -> bool {
            depth > 0 && matches!(ch, ',' | '}')
        }

        /// The regex for the token starting at `ch`, advancing past it.
        fn piece(&mut self, ch: char, depth: usize) -> Option<String> {
            match ch {
                '\\' => {
                    let next = self.peek(1);
                    self.advance(1_usize.saturating_add(usize::from(next.is_some())));
                    Some(literal(next.unwrap_or('\\')))
                }
                '*' => Some(self.stars(depth)),
                '?' => {
                    self.advance(1);
                    Some("[^/]".to_owned())
                }
                '[' => self.class(),
                '{' => self.braces(depth),
                other => {
                    self.advance(1);
                    Some(literal(other))
                }
            }
        }

        fn stars(&mut self, depth: usize) -> String {
            let start = self.segment_start(depth);
            let run = (0..self.chars.len())
                .take_while(|idx| self.peek(*idx) == Some('*'))
                .count();
            self.advance(run);

            if run < 2 || !start {
                return "[^/]*".to_owned();
            }

            match self.peek(0) {
                Some('/') => {
                    self.advance(1);
                    "(?:.*/)?".to_owned()
                }
                None => ".*".to_owned(),
                Some(',' | '}') if depth > 0 => ".*".to_owned(),
                Some(_) => "[^/]*".to_owned(),
            }
        }

        fn braces(&mut self, depth: usize) -> Option<String> {
            self.advance(1);
            let mut alternatives = Vec::new();

            let mut more = true;

            while more {
                alternatives.push(self.sequence(depth.saturating_add(1))?);
                more = self.peek(0)? == ',';
                self.advance(1);
            }

            Some(format!("(?:{})", alternatives.join("|")))
        }

        fn class_char(&mut self) -> Option<char> {
            let mut ch = self.peek(0)?;
            self.advance(1);

            if ch == '\\' {
                ch = self.peek(0)?;
                self.advance(1);
            }

            Some(ch)
        }

        /// One class member or range, appended to `body`.
        fn class_item(&mut self, body: &mut String) -> Option<()> {
            let lo = self.class_char()?;

            if self.peek(0) == Some('-') && self.peek(1).is_some_and(|num| num != ']') {
                self.advance(1);
                let hi = self.class_char()?;

                (lo <= hi).then_some(())?;
                body.push_str(&literal(lo));
                body.push('-');
                body.push_str(&literal(hi));
            } else {
                *body += &literal(lo);
            }

            Some(())
        }

        fn class(&mut self) -> Option<String> {
            self.advance(1);
            let negated = matches!(self.peek(0), Some('!' | '^'));
            self.advance(usize::from(negated));
            let mut body = String::new();
            let mut first = true;

            while first || self.peek(0)? != ']' {
                first = false;
                self.class_item(&mut body)?;
            }

            self.advance(1);

            Some(if negated {
                format!("[^{body}\\u{{2f}}]")
            } else {
                format!("[{body}]")
            })
        }
    }
}
