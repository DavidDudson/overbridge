//! `src/check-pass.ts`: pass and failure stores, tree and input stamps, replay lines and output tails.
//!
//! `check-passes.json` and `check-failures.json` are byte-compatible with the TypeScript ones: the same keys in the same
//! order, one compact JSON line, written to a temp file and renamed. Git reads sit behind [`Worktree`] so the stamps
//! stay pure. A store keeps the order of its file (a JS object's insertion order), oldest entry first.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ob_shellview::js;
use serde::Serialize;
use serde::ser::{SerializeMap as _, Serializer};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// Commands remembered: enough for every repo's usual set, few enough to stay one small file.
pub const KEPT_PASSES: usize = 500;

/// How long a failure is replayed: what it depended on besides the tree (an install, a service) may have changed since.
pub const FAILURE_MAX_AGE_MS: f64 = 600_000.0;

/// The same for a test command, the one kind that flakes on an unchanged tree.
pub const TEST_FAILURE_MAX_AGE_MS: f64 = 120_000.0;

/// The lines and characters of output kept per failure.
pub const TAIL_LINES: usize = 40;
pub const TAIL_CHARS: usize = 4_000;

#[expect(
    clippy::cast_possible_truncation,
    clippy::trivially_copy_pass_by_ref,
    reason = "guarded: only whole numbers below 2^53 become integers; serde's serialize_with takes a reference"
)]
fn ser_number<Source: Serializer>(
    value: &f64,
    string: Source,
) -> Result<Source::Ok, Source::Error> {
    if value.fract() == 0.0 && value.abs() < 9.0e15 {
        string.serialize_i64(*value as i64)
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

pub type PassStore = Store<Pass>;
pub type FailureStore = Store<Failure>;

impl<Elem> Default for Store<Elem> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<Elem> Store<Elem> {
    pub fn get(&self, key: &str) -> Option<&Elem> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, val)| val)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    /// `key` set to `value` (or dropped, for none) at the end, the oldest entries dropped past [`KEPT_PASSES`].
    fn replaced(self, key: &str, value: Option<Elem>) -> Self {
        let mut entries: Vec<(String, Elem)> =
            self.0.into_iter().filter(|(name, _)| name != key).collect();
        entries.extend(value.map(|val| (key.to_owned(), val)));
        entries.drain(..entries.len().saturating_sub(KEPT_PASSES));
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

fn json<Elem: Serialize>(value: &Elem) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

pub fn passes_file(meta: &Path) -> PathBuf {
    meta.join("check-passes.json")
}

pub fn failures_file(meta: &Path) -> PathBuf {
    meta.join("check-failures.json")
}

fn whole_number(val: &Value) -> Option<i64> {
    val.as_i64().or_else(|| {
        val.as_f64()
            .filter(|func| func.fract() == 0.0 && func.abs() < 9.0e15)
            .map(
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "guarded: whole and below 2^53"
                )]
                |func| func as i64,
            )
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
pub fn read_passes(meta: &Path) -> PassStore {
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
pub fn pass_key(repo: &str, dir: &str, command: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(json(&[repo, dir, command]).as_bytes())
    )
}

/// Whether a run that started on tree `before` may record a pass: it passed and the worktree did not change under it.
pub fn should_record(code: i64, before: Option<&str>, after: Option<&str>) -> bool {
    code == 0 && before.is_some() && after == before
}

/// Whether exactly `command` in `repo`, run from repo-relative `dir`, last passed on `tree`.
pub fn passed_on(store: &PassStore, repo: &str, command: &str, tree: &str, dir: &str) -> bool {
    store
        .get(&pass_key(repo, dir, command))
        .is_some_and(|pred| pred.tree == tree)
}

/// `store` with `command`'s pass on `tree` recorded, the oldest dropped past [`KEPT_PASSES`].
pub fn with_pass(
    store: PassStore,
    repo: &str,
    command: &str,
    tree: &str,
    at_ms: f64,
    dir: &str,
) -> PassStore {
    store.replaced(
        &pass_key(repo, dir, command),
        Some(Pass {
            tree: tree.to_owned(),
            at_ms,
        }),
    )
}

/// Record a pass. Two checks ending together can drop one entry, which only costs a rerun. Best effort, never panics.
pub fn record_pass(meta: &Path, repo: &str, command: &str, tree: &str, at_ms: f64, dir: &str) {
    let store = with_pass(read_passes(meta), repo, command, tree, at_ms, dir);
    // best effort: a failed write only costs a rerun
    write_atomic(&passes_file(meta), &format!("{}\n", json(&store)), false).unwrap_or(());
}

/// The failure to replay for exactly `command` in `repo`, run from repo-relative `dir`, on `tree`, if it is younger
/// than its kind's limit. A passing rerun on the same stamp is a pass, which is answered before this is read.
pub fn failed_on<'a>(
    store: &'a FailureStore,
    repo: &str,
    command: &str,
    tree: &str,
    dir: &str,
    now_ms: f64,
) -> Option<&'a Failure> {
    let failure = store.get(&pass_key(repo, dir, command))?;
    let limit = if check_kind(command) == "test" {
        TEST_FAILURE_MAX_AGE_MS
    } else {
        FAILURE_MAX_AGE_MS
    };

    (failure.tree == tree
        && now_ms - failure.at_ms < limit
        && replayable_failure(failure.exit, &failure.tail))
    .then_some(failure)
}

/// Exits that say nothing about the inputs: no turn in the queue (75), the time limit (124), a stall or kill (137) and any signal (128+).
pub const fn cacheable_exit(code: i64) -> bool {
    code == 1 || code == 2
}

/// Matched ASCII-case-insensitively, as a JS `/i` regex without `u` does.
const NETWORK_FAILURE: &str = "ECONNREFUSED|ECONNRESET|ETIMEDOUT|ENOTFOUND|EAI_AGAIN|ENETUNREACH|EHOSTUNREACH|ERR_SOCKET_TIMEOUT|socket hang up|FetchError|getaddrinfo|could not resolve host|network is unreachable|connection (?:refused|reset|timed out)|TLS handshake timeout";

pub fn network_failure(tail: &str) -> bool {
    js::is_match(
        &js::re(&NETWORK_FAILURE.to_ascii_lowercase(), ""),
        &tail.to_ascii_lowercase(),
    )
}

pub fn replayable_failure(code: i64, tail: &str) -> bool {
    cacheable_exit(code) && !network_failure(tail)
}

/// What a replayed failure was stamped on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayScope {
    Tree,
    Inputs,
}

impl ReplayScope {
    pub const fn text(self) -> &'static str {
        match self {
            Self::Tree => "this exact tree",
            Self::Inputs => "these exact inputs",
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a whole number of minutes, clamped at zero"
)]
pub fn replay_line(exit: i64, age_ms: f64, scope: ReplayScope, command: &str) -> String {
    let minutes = (age_ms / 60_000.0 + 0.5).floor().max(0.0) as i64;

    format!(
        "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit {exit} {minutes} min ago on {}; ignored files and the environment are not compared: {command}",
        scope.text()
    )
}

/// `store` with the failure recorded, or, with `failure` none, the command's entry dropped.
pub fn with_failure(
    store: FailureStore,
    repo: &str,
    command: &str,
    failure: Option<Failure>,
    dir: &str,
) -> FailureStore {
    store.replaced(&pass_key(repo, dir, command), failure)
}

/// Record a failure (`failure`) or clear the command's entry (a pass), in a `0600` file. Best effort, never panics.
pub fn record_failure(meta: &Path, repo: &str, command: &str, failure: Option<Failure>, dir: &str) {
    let store = read_failures(meta);

    if failure.is_none() && !store.contains_key(&pass_key(repo, dir, command)) {
        return;
    }

    let text = format!(
        "{}\n",
        json(&with_failure(store, repo, command, failure, dir))
    );
    // best effort: a failed write only costs a rerun
    write_atomic(&failures_file(meta), &text, true).unwrap_or(());
}

/// What a failed check was, from its command by a rough word match: the class `history --by failures` shows.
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
pub fn failure_kind(code: i64, command: &str) -> &'static str {
    match code {
        75 => "queue",
        124 => "timeout",
        ch if ch >= 128 => "killed",
        _ => check_kind(command),
    }
}

/// The last line a failed check prints, for the hook's failure class.
pub fn failure_marker(kind: &str, replayed: bool) -> String {
    format!(
        "overbridge check failed [{kind}{}]",
        if replayed { " unchanged" } else { "" }
    )
}

/// Whether a command may read a git ref (`--changed`, `--base`, `--since`, `--related`, an `origin/` word).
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
                _ => words.get(idx + 1).copied(),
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

/// The stamp of a command that names git refs: `tree` plus what each ref resolves to, so a moved ref (a fetch) is another stamp.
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

/// The git and filesystem reads of a worktree: `git ls-files -z --cached --others --exclude-standard` run in `dir` (none when
/// it fails or its output is too large), and a file under `dir` (none when unreadable). The real one bounds the git call.
pub trait Worktree {
    fn ls_files(&self, dir: &str) -> Option<String>;
    fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>>;
}

/// The stamp of the files `globs` match: a digest of the globs, then each matching path with its content digest, in path order.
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

        found += 1;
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
mod glob {
    use ob_shellview::js;

    type Matcher = Box<dyn Fn(&str) -> bool>;

    pub(super) struct Glob {
        matcher: Option<Matcher>,
        negate: bool,
    }

    impl Glob {
        pub(super) fn new(glob: &str) -> Self {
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

        pub(super) fn is_match(&self, path: &str) -> bool {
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
        fn peek(&self, offset: usize) -> Option<char> {
            self.chars.get(self.at + offset).copied()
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

            while let Some(ch) = self.peek(0) {
                if depth > 0 && matches!(ch, ',' | '}') {
                    break;
                }

                match ch {
                    '\\' => {
                        let next = self.peek(1);
                        out += &literal(next.unwrap_or('\\'));
                        self.at += if next.is_some() { 2 } else { 1 };
                    }
                    '*' => out += &self.stars(depth),
                    '?' => {
                        out += "[^/]";
                        self.at += 1;
                    }
                    '[' => out += &self.class()?,
                    '{' => out += &self.braces(depth)?,
                    other => {
                        out += &literal(other);
                        self.at += 1;
                    }
                }
            }

            Some(out)
        }

        fn stars(&mut self, depth: usize) -> String {
            let start = self.segment_start(depth);
            let run = (0..self.chars.len())
                .take_while(|idx| self.peek(*idx) == Some('*'))
                .count();
            self.at += run;

            if run < 2 || !start {
                return "[^/]*".to_owned();
            }

            match self.peek(0) {
                Some('/') => {
                    self.at += 1;
                    "(?:.*/)?".to_owned()
                }
                None => ".*".to_owned(),
                Some(',' | '}') if depth > 0 => ".*".to_owned(),
                Some(_) => "[^/]*".to_owned(),
            }
        }

        fn braces(&mut self, depth: usize) -> Option<String> {
            self.at += 1;
            let mut alternatives = Vec::new();

            loop {
                alternatives.push(self.sequence(depth + 1)?);

                let more = self.peek(0)? == ',';
                self.at += 1;

                if !more {
                    break;
                }
            }

            Some(format!("(?:{})", alternatives.join("|")))
        }

        fn class_char(&mut self) -> Option<char> {
            let mut ch = self.peek(0)?;
            self.at += 1;

            if ch == '\\' {
                ch = self.peek(0)?;
                self.at += 1;
            }

            Some(ch)
        }

        fn class(&mut self) -> Option<String> {
            self.at += 1;
            let negated = matches!(self.peek(0), Some('!' | '^'));
            self.at += usize::from(negated);
            let mut body = String::new();
            let mut first = true;

            loop {
                if self.peek(0)? == ']' && !first {
                    self.at += 1;
                    break;
                }

                first = false;
                let lo = self.class_char()?;

                if self.peek(0) == Some('-') && self.peek(1).is_some_and(|num| num != ']') {
                    self.at += 1;
                    let hi = self.class_char()?;

                    if lo > hi {
                        return None;
                    }

                    body.push_str(&literal(lo));
                    body.push('-');
                    body.push_str(&literal(hi));
                } else {
                    body += &literal(lo);
                }
            }

            Some(if negated {
                format!("[^{body}\\u{{2f}}]")
            } else {
                format!("[{body}]")
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::collections::BTreeMap;

    type StampCase<'a> = (&'a [&'a str], &'a [(&'a str, &'a str)], &'a str, &'a str);
    type RefCase<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)], Option<&'a str>);

    struct Gone;

    impl InputsDeps for Gone {
        fn list(&self) -> Vec<String> {
            strings(&["a.txt"])
        }

        fn read(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    struct Files(BTreeMap<String, Vec<u8>>);

    impl Files {
        fn of(entries: &[(&str, &str)]) -> Self {
            Self(
                entries
                    .iter()
                    .map(|(pred, ch)| ((*pred).to_owned(), ch.as_bytes().to_vec()))
                    .collect(),
            )
        }
    }

    impl InputsDeps for Files {
        fn list(&self) -> Vec<String> {
            self.0.keys().cloned().collect()
        }

        fn read(&self, path: &str) -> Option<Vec<u8>> {
            self.0.get(path).cloned()
        }
    }

    fn strings(left: &[&str]) -> Vec<String> {
        left.iter().map(|string| (*string).to_owned()).collect()
    }

    fn stamp(globs: &[&str], files: &[(&str, &str)], salt: &str) -> Option<String> {
        inputs_stamp(&strings(globs), &Files::of(files), salt)
    }

    const STAMPED: f64 = 1_700_000_000_000.0;

    fn failure(tree: &str, exit: i64) -> Failure {
        Failure {
            tree: tree.to_owned(),
            at_ms: STAMPED,
            exit,
            tail: "boom".to_owned(),
        }
    }

    /// Recorded from `passKey` in `src/check-pass.ts`.
    #[test]
    fn pass_key_is_the_ts_digest() {
        let cases: &[(&str, &str, &str, &str)] = &[
            (
                "app",
                "",
                "just test",
                "b66df712699376c68abb62bf8ffc2ac86fe98e3f52c8b29f88ece9fb303fc784",
            ),
            (
                "app",
                "packages/a",
                "vitest run ./unit.test.ts",
                "fe9e71fc12fedee407580d586d853b1434d4433d425a75f41c7f8ca6cf932208",
            ),
            (
                "r\"x",
                "d\\ir",
                "echo 'é' \n tab\t 😀 \u{1}",
                "7c557d15e8f3afac9eccf02da462278d3c96a136e1071f267313c8cc1da47c30",
            ),
            (
                "",
                "",
                "",
                "799c55d702efedb7750db18b36386fc3a3f4be7dddcfb649adeb41a3ed0da228",
            ),
        ];

        for (repo, dir, command, key) in cases {
            assert_eq!(pass_key(repo, dir, command), *key, "{repo} {dir} {command}");
        }
    }

    /// Recorded from `inputsStamp` in `src/check-pass.ts` (`**` also covers a dotdir, a non-BMP and a BMP-top path: UTF-16 order).
    #[test]
    fn inputs_stamp_is_the_ts_digest() {
        let cases: &[StampCase<'_>] = &[
            (
                &["package.json", "src/**"],
                &[("package.json", "1"), ("src/a.ts", "a"), ("README.md", "x")],
                "",
                "inputs:0503d60acb9dd1ffc89d0a79f17b48f6123141e692b7b03deff5619ab6de9ca4",
            ),
            (
                &["./package.json"],
                &[("package.json", "1")],
                "/ws/one",
                "inputs:53e986eae1048028efd8206200b7557a70b9d9f5ea354e8aec2161172b0dfebc",
            ),
            (
                &["**"],
                &[
                    (".github/x", "1"),
                    ("é.txt", "é"),
                    ("z.txt", "z"),
                    ("𐀀.txt", "astral"),
                    ("￿.txt", "bmp"),
                ],
                "/ws/two",
                "inputs:7d6683d605cbc5e06e0d90fa52a8f466efe8c282a1e67ef82da3a30684feba70",
            ),
            (
                &["*.txt", "src/**/*.ts"],
                &[
                    ("a.txt", "1"),
                    ("src/x/b.ts", "2"),
                    ("src/c.ts", "3"),
                    ("d/e.txt", "4"),
                ],
                "",
                "inputs:bbad8f0a50a1ad422012b8442e4a43e299fcf5532349bfe693ff9dd6da57386d",
            ),
        ];

        for (globs, files, salt, expected) in cases {
            assert_eq!(
                stamp(globs, files, salt).as_deref(),
                Some(*expected),
                "{globs:?}"
            );
        }
    }

    #[test]
    fn inputs_stamp_ignores_what_no_glob_matches_and_follows_what_one_does() {
        let globs = ["src/**"];
        let base = stamp(&globs, &[("src/a.ts", "a")], "");

        assert_eq!(
            stamp(
                &globs,
                &[("src/a.ts", "a"), ("README.md", "x"), ("new.txt", "n")],
                ""
            ),
            base
        );
        assert_ne!(stamp(&globs, &[("src/a.ts", "b")], ""), base);
        assert_ne!(
            stamp(&globs, &[("src/a.ts", "a"), ("src/b.ts", "")], ""),
            base
        );
        assert_ne!(stamp(&globs, &[("src/a.ts", "a")], "/ws/one"), base);
        assert_ne!(stamp(&["src/*"], &[("src/a.ts", "a")], ""), base);
        assert_eq!(
            stamp(&["./src/**"], &[("src/a.ts", "a")], "").is_some(),
            true
        );
    }

    #[test]
    fn inputs_stamp_is_none_without_a_readable_match() {
        assert_eq!(stamp(&["nothing/**"], &[("a.txt", "1")], ""), None);

        assert_eq!(inputs_stamp(&strings(&["a.txt"]), &Gone, ""), None);
    }

    #[test]
    fn an_unreadable_input_is_skipped() {
        struct HalfGone;
        impl InputsDeps for HalfGone {
            fn list(&self) -> Vec<String> {
                strings(&["src/a.ts", "src/b.ts"])
            }
            fn read(&self, pred: &str) -> Option<Vec<u8>> {
                (pred == "src/a.ts").then(|| b"a".to_vec())
            }
        }

        assert_eq!(
            inputs_stamp(&strings(&["src/**"]), &HalfGone, ""),
            stamp(&["src/**"], &[("src/a.ts", "a")], "")
        );
    }

    struct FakeGit {
        listing: Option<&'static str>,
    }

    impl Worktree for FakeGit {
        fn ls_files(&self, dir: &str) -> Option<String> {
            assert_eq!(dir, "/ws/app");
            self.listing.map(str::to_owned)
        }

        fn read(&self, dir: &str, path: &str) -> Option<Vec<u8>> {
            assert_eq!(dir, "/ws/app");
            (path != "gone.ts").then(|| path.as_bytes().to_vec())
        }
    }

    #[test]
    fn worktree_stamp_dedupes_the_listing_and_salts_with_the_dir() {
        let git = FakeGit {
            listing: Some("src/a.ts\0src/a.ts\0\0src/b.ts\0gone.ts\0"),
        };
        let globs = strings(&["**"]);
        let expected = inputs_stamp(
            &globs,
            &Files::of(&[("src/a.ts", "src/a.ts"), ("src/b.ts", "src/b.ts")]),
            "/ws/app",
        );

        assert_eq!(worktree_inputs_stamp("/ws/app", &globs, &git), expected);
        assert!(expected.is_some());
        assert_eq!(
            worktree_inputs_stamp("/ws/app", &globs, &FakeGit { listing: None }),
            None
        );
    }

    /// Recorded from `new Bun.Glob(glob).match(path)`.
    #[test]
    fn glob_matches_bun() {
        let cases: &[(&str, &str, bool)] = &[
            ("*", "a", true),
            ("*", ".a", true),
            ("*", "a/b", false),
            ("**", "a/b", true),
            ("**", ".a/b", true),
            ("**/*.ts", "a.ts", true),
            ("**/*.ts", "x/y/a.ts", true),
            ("**/*.ts", "x/.y/a.ts", true),
            ("src/**", "src/a", true),
            ("src/**", "src/a/b", true),
            ("src/**", "src", false),
            ("src/**/", "src/a", false),
            ("src/**/b", "src/b", true),
            ("src/**/b", "src/a/b", true),
            ("src/**/b", "src/a/c/b", true),
            ("a?c", "abc", true),
            ("a?c", "a/c", false),
            ("a?c", "a.c", true),
            ("?", "é", true),
            ("?", "😀", true),
            ("*", "😀", true),
            ("[abc]", "b", true),
            ("[a-c]x", "bx", true),
            ("[!a]", "b", true),
            ("[!a]", "a", false),
            ("[^a]", "b", true),
            ("[^a]", "a", false),
            ("[a", "[a", false),
            ("a]", "a]", true),
            ("{a,b}", "a", true),
            ("{a,b}", "c", false),
            ("{a,b/c}", "b/c", true),
            ("{a,{b,c}}", "c", true),
            ("{a}", "a", true),
            ("{a}", "{a}", false),
            ("{}", "{}", false),
            ("a{,b}", "a", true),
            ("a{,b}", "ab", true),
            ("{a,b", "{a,b", false),
            ("a,b", "a,b", true),
            ("\\*", "*", true),
            ("\\*", "a", false),
            ("\\a", "a", true),
            ("\\\\", "\\", true),
            ("!a", "b", true),
            ("!a", "a", false),
            ("!!a", "a", true),
            ("a!", "a!", true),
            ("a*b", "a/b", false),
            ("a*b", "axb", true),
            ("a*b", "ab", true),
            ("*.txt", "a.txt", true),
            ("*.txt", ".txt", true),
            ("**/a", "a", true),
            ("**/a", "x/a", true),
            ("a/**", "a", false),
            ("a/**", "a/", true),
            ("a/**/", "a/b/", true),
            ("**/**", "a", true),
            ("a**b", "axb", true),
            ("a**b", "a/b", false),
            ("a**b", "ax/yb", false),
            ("**a", "x/a", false),
            ("**a", "xa", true),
            ("a/*", "a/b", true),
            ("a/*", "a/b/c", false),
            ("./a", "a", false),
            ("a//b", "a/b", false),
            ("[a-z]*", "abc", true),
            ("[]a]", "a", true),
            ("[]a]", "]", true),
            ("[a-]", "-", true),
            ("[[:alpha:]]", "a", false),
            ("*(a|b)", "a", false),
            ("+(a)", "a", false),
            ("@(a)", "a", false),
            ("a.b", "a.b", true),
            ("a.b", "axb", false),
            ("(a)", "(a)", true),
            ("a+", "a+", true),
            ("a+", "aa", false),
            ("a|b", "a", false),
            ("a|b", "a|b", true),
            ("$a", "$a", true),
            ("^a", "^a", true),
            ("[\\]]", "]", true),
            ("{a,b}c", "bc", true),
            ("*{a,b}", "xb", true),
            ("**/{a,b}", "x/b", true),
            ("{**/a,b}", "x/a", true),
            ("[a-c", "a", false),
            ("*", "a\nb", true),
            ("a", "A", false),
            ("é", "é", true),
            ("[é-ü]", "ö", true),
            ("[😀]", "😀", true),
            ("package.json", "package.json", true),
            ("src/**/*.ts", "src/a.ts", true),
            ("src/**/*.ts", "src/x/a.ts", true),
            ("*.{ts,js}", "a.js", true),
            ("**/*", "a", true),
            ("**/*", "a/b", true),
        ];

        let wrong: Vec<String> = cases
            .iter()
            .filter(|(guard, pred, want)| glob::Glob::new(guard).is_match(pred) != *want)
            .map(|(guard, pred, want)| format!("{guard:?} {pred:?} want {want}"))
            .collect();

        assert_eq!(wrong, Vec::<String>::new());
    }

    #[test]
    fn a_pass_matches_only_the_same_repo_command_tree_and_dir() {
        let store = with_pass(PassStore::default(), "app", "just test", "t1", 1.0, "");

        assert!(passed_on(&store, "app", "just test", "t1", ""));
        assert!(!passed_on(&store, "app", "just test", "t2", ""));
        assert!(!passed_on(&store, "app", "just lint", "t1", ""));
        assert!(!passed_on(&store, "other", "just test", "t1", ""));
        assert!(!passed_on(&store, "app", "just test", "t1", "packages/a"));

        let sub = with_pass(PassStore::default(), "app", "c", "t1", 1.0, "packages/a");
        assert!(passed_on(&sub, "app", "c", "t1", "packages/a"));
        assert!(!passed_on(&sub, "app", "c", "t1", "packages/b"));
    }

    #[test]
    fn a_later_pass_replaces_the_earlier_tree_and_moves_to_the_end() {
        let store = with_pass(PassStore::default(), "app", "c", "t1", 1.0, "");
        let store = with_pass(store, "app", "other", "t", 2.0, "");
        let store = with_pass(store, "app", "c", "t2", 3.0, "");

        assert!(!passed_on(&store, "app", "c", "t1", ""));
        assert!(passed_on(&store, "app", "c", "t2", ""));
        assert_eq!(
            store.keys().collect::<Vec<_>>(),
            [pass_key("app", "", "other"), pass_key("app", "", "c")]
        );
    }

    #[test]
    fn only_the_newest_kept_passes_stay() {
        let store = (0..KEPT_PASSES + 5).fold(PassStore::default(), |string, idx| {
            with_pass(string, "app", &format!("c{idx}"), "t", 0.0, "")
        });

        assert_eq!(store.len(), KEPT_PASSES);
        assert!(!passed_on(&store, "app", "c0", "t", ""));
        assert!(passed_on(
            &store,
            "app",
            &format!("c{}", KEPT_PASSES + 4),
            "t",
            ""
        ));
    }

    #[rstest]
    #[case::passed(0, Some("t1"), Some("t1"), true)]
    #[case::failed(1, Some("t1"), Some("t1"), false)]
    #[case::tree_moved(0, Some("t1"), Some("t2"), false)]
    #[case::tree_lost(0, Some("t1"), None, false)]
    #[case::never_stamped(0, None, None, false)]
    fn a_pass_records_only_on_an_unchanged_tree(
        #[case] code: i64,
        #[case] before: Option<&str>,
        #[case] after: Option<&str>,
        #[case] expected: bool,
    ) {
        assert_eq!(should_record(code, before, after), expected);
    }

    /// Recorded from `JSON.stringify` of the TS stores: same keys, key order and number text.
    #[test]
    fn stores_serialize_to_the_ts_bytes() {
        let passes = with_pass(
            with_pass(PassStore::default(), "app", "a", "t1", 1.5, ""),
            "app",
            "b",
            "t2",
            2.0,
            "",
        );
        assert_eq!(
            json(&passes),
            "{\"361bc9d2b21d6e55efc988fb147a1846acc8a58ae423cc9058f52313d2640ec2\":{\"tree\":\"t1\",\"atMs\":1.5},\"fbcc689a42ca45f118cb07fb2c4bd90e8ba91da0d630a41c2379200986a93cd8\":{\"tree\":\"t2\",\"atMs\":2}}"
        );

        let tail = "boom \"q\" \u{1} é 😀 \u{2028} \u{7f}\n";
        let failures = with_failure(
            with_failure(
                FailureStore::default(),
                "app",
                "a",
                Some(Failure {
                    tree: "t1".to_owned(),
                    at_ms: 5.0,
                    exit: 2,
                    tail: tail.to_owned(),
                }),
                "",
            ),
            "app",
            "b",
            Some(Failure {
                tree: "t2".to_owned(),
                at_ms: 6.0,
                exit: 1,
                tail: String::new(),
            }),
            "sub",
        );
        assert_eq!(
            json(&failures),
            "{\"361bc9d2b21d6e55efc988fb147a1846acc8a58ae423cc9058f52313d2640ec2\":{\"tree\":\"t1\",\"atMs\":5,\"exit\":2,\"tail\":\"boom \\\"q\\\" \\u0001 é 😀 \u{2028} \u{7f}\\n\"},\"8d8dccfeb8303881609d1baa710a2ef9ffb7b7d24d94210a9c9d1dab65011cb0\":{\"tree\":\"t2\",\"atMs\":6,\"exit\":1,\"tail\":\"\"}}"
        );
    }

    #[test]
    fn passes_round_trip_through_the_file_and_a_bad_file_reads_as_empty() {
        let meta = tempfile::tempdir().unwrap();
        assert_eq!(read_passes(meta.path()), PassStore::default());

        record_pass(meta.path(), "app", "just test", "t1", 5.0, "");
        record_pass(meta.path(), "app", "just lint", "t2", 6.0, "sub");
        let text = std::fs::read_to_string(passes_file(meta.path())).unwrap();
        assert_eq!(
            text,
            format!(
                "{{\"{}\":{{\"tree\":\"t1\",\"atMs\":5}},\"{}\":{{\"tree\":\"t2\",\"atMs\":6}}}}\n",
                pass_key("app", "", "just test"),
                pass_key("app", "sub", "just lint")
            )
        );
        let read = read_passes(meta.path());
        assert!(passed_on(&read, "app", "just test", "t1", ""));
        assert!(passed_on(&read, "app", "just lint", "t2", "sub"));

        for bad in ["{not json", "[]", "\"x\"", "null", ""] {
            std::fs::write(passes_file(meta.path()), bad).unwrap();
            assert_eq!(read_passes(meta.path()), PassStore::default(), "{bad}");
        }

        std::fs::write(
            passes_file(meta.path()),
            r#"{"k":{"tree":3,"atMs":1},"j":"x","m":{"tree":"t"},"ok":{"tree":"t","atMs":2},"a":[]}"#,
        )
        .unwrap();
        assert_eq!(read_passes(meta.path()).keys().collect::<Vec<_>>(), ["ok"]);
    }

    #[test]
    fn a_file_keeps_its_key_order_when_read_and_rewritten() {
        let meta = tempfile::tempdir().unwrap();
        std::fs::write(
            passes_file(meta.path()),
            r#"{"zz":{"tree":"a","atMs":1},"aa":{"tree":"b","atMs":2}}"#,
        )
        .unwrap();
        record_pass(meta.path(), "app", "c", "t", 3.0, "");
        let text = std::fs::read_to_string(passes_file(meta.path())).unwrap();

        assert!(
            text.starts_with(r#"{"zz":{"tree":"a","atMs":1},"aa":{"tree":"b","atMs":2},""#),
            "{text}"
        );
        assert_eq!(
            std::fs::read_dir(meta.path()).unwrap().count(),
            1,
            "no temp file is left behind"
        );
    }

    #[test]
    fn a_failure_replays_only_on_the_stamp_it_failed_on() {
        let meta = tempfile::tempdir().unwrap();
        record_failure(
            meta.path(),
            "app",
            "vitest run a.ts",
            Some(failure("t1", 2)),
            "",
        );
        let store = read_failures(meta.path());
        let at = |ch: &str, tree: &str, dir: &str| {
            failed_on(&store, "app", ch, tree, dir, STAMPED + 1.0).cloned()
        };

        assert_eq!(at("vitest run a.ts", "t1", ""), Some(failure("t1", 2)));
        assert_eq!(at("vitest run a.ts", "t2", ""), None);
        assert_eq!(at("vitest run b.ts", "t1", ""), None);
        assert_eq!(at("vitest run a.ts", "t1", "sub"), None);
    }

    #[test]
    fn a_failure_file_is_private_and_a_pass_or_new_failure_replaces_the_entry() {
        use std::os::unix::fs::PermissionsExt as _;

        let meta = tempfile::tempdir().unwrap();
        assert_eq!(read_failures(meta.path()), FailureStore::default());

        record_failure(meta.path(), "app", "x", Some(failure("t1", 1)), "");
        let mode = std::fs::metadata(failures_file(meta.path()))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        record_failure(meta.path(), "app", "x", Some(failure("t2", 2)), "");
        let store = read_failures(meta.path());
        assert_eq!(store.len(), 1);
        assert_eq!(
            failed_on(&store, "app", "x", "t2", "", STAMPED).map(|func| func.exit),
            Some(2)
        );
        assert_eq!(failed_on(&store, "app", "x", "t1", "", STAMPED), None);

        record_failure(meta.path(), "app", "x", None, "");
        assert_eq!(read_failures(meta.path()), FailureStore::default());

        let before = std::fs::read(failures_file(meta.path())).unwrap();
        record_failure(meta.path(), "app", "never-failed", None, "");
        assert_eq!(std::fs::read(failures_file(meta.path())).unwrap(), before);
    }

    #[test]
    fn a_corrupt_failure_file_reads_as_empty_and_bad_entries_are_dropped() {
        let meta = tempfile::tempdir().unwrap();

        for bad in [r#"{"k":{"tree":1},"j":["#, r#"{"k":{"tree":1}}"#] {
            std::fs::write(failures_file(meta.path()), bad).unwrap();
            assert_eq!(read_failures(meta.path()), FailureStore::default());
        }

        std::fs::write(
            failures_file(meta.path()),
            r#"{"a":{"tree":"t","atMs":1,"exit":1.5,"tail":""},"b":{"tree":"t","atMs":1,"exit":2,"tail":"x"},"c":{"tree":"t","atMs":1,"exit":2}}"#,
        )
        .unwrap();
        assert_eq!(read_failures(meta.path()).keys().collect::<Vec<_>>(), ["b"]);
    }

    #[rstest]
    #[case::fresh(1_000.0 + FAILURE_MAX_AGE_MS - 1.0, "tsc --noEmit", true)]
    #[case::expired(1_000.0 + FAILURE_MAX_AGE_MS, "tsc --noEmit", false)]
    #[case::test_fresh(1_000.0 + TEST_FAILURE_MAX_AGE_MS - 1.0, "vitest run a.ts", true)]
    #[case::test_expired(1_000.0 + TEST_FAILURE_MAX_AGE_MS, "vitest run a.ts", false)]
    #[case::non_test_outlives_a_test(1_000.0 + TEST_FAILURE_MAX_AGE_MS, "tsc --noEmit", true)]
    fn a_failure_replays_only_while_young(
        #[case] now: f64,
        #[case] command: &str,
        #[case] replayed: bool,
    ) {
        let aged = Failure {
            at_ms: 1_000.0,
            ..failure("t1", 1)
        };
        let store = with_failure(FailureStore::default(), "app", command, Some(aged), "");

        assert_eq!(
            failed_on(&store, "app", command, "t1", "", now).is_some(),
            replayed
        );
    }

    #[test]
    fn only_the_newest_kept_failures_stay() {
        let store = (0..KEPT_PASSES + 3).fold(FailureStore::default(), |string, idx| {
            with_failure(string, "app", &format!("c{idx}"), Some(failure("t", 1)), "")
        });

        assert_eq!(store.len(), KEPT_PASSES);
        assert_eq!(failed_on(&store, "app", "c0", "t", "", STAMPED), None);
        assert!(
            failed_on(
                &store,
                "app",
                &format!("c{}", KEPT_PASSES + 2),
                "t",
                "",
                STAMPED
            )
            .is_some()
        );
    }

    #[rstest]
    #[case(0, false)]
    #[case(1, true)]
    #[case(2, true)]
    #[case(3, false)]
    #[case(75, false)]
    #[case(124, false)]
    #[case(126, false)]
    #[case(127, false)]
    #[case(137, false)]
    #[case(143, false)]
    fn exit_codes_that_say_something_about_the_inputs(#[case] code: i64, #[case] ok: bool) {
        assert_eq!(cacheable_exit(code), ok);
    }

    #[test]
    fn a_failed_exit_is_replayed_only_when_cacheable_and_not_a_network_error() {
        let with_tail = |exit: i64, tail: &str| {
            let store = with_failure(
                FailureStore::default(),
                "app",
                "x",
                Some(Failure {
                    tail: tail.to_owned(),
                    ..failure("t1", exit)
                }),
                "",
            );
            failed_on(&store, "app", "x", "t1", "", STAMPED).is_some()
        };

        assert!(with_tail(1, "boom"));
        assert!(!with_tail(1, "npm ERR! code ECONNRESET"));
        assert!(!with_tail(3, "boom"));
        assert!(!with_tail(124, "boom"));
    }

    /// Recorded from `networkFailure` in `src/check-pass.ts`.
    #[test]
    fn network_failure_matches_ts() {
        let cases: &[(&str, bool)] = &[
            (
                "FetchError: request to https://registry failed, reason: getaddrinfo ENOTFOUND registry",
                true,
            ),
            ("ERR_SOCKET_TIMEOUT while fetching", true),
            ("src/a.ts(3,1): error TS2304: Cannot find name 'x'.", false),
            ("npm ERR! code ECONNRESET", true),
            ("Connection Refused", true),
            ("connection timed out", true),
            ("could not resolve host: x", true),
            ("CONNECTION RESET by peer", true),
            ("TLS handshake timeout", true),
            ("ſocket hang up", false),
            ("socket hang up", true),
            ("network is unreachable", true),
            ("EAI_AGAIN", true),
            ("econnrefused", true),
            ("", false),
        ];

        for (tail, expected) in cases {
            assert_eq!(network_failure(tail), *expected, "{tail:?}");
        }
    }

    /// Recorded from `replayLine` in `src/check-pass.ts`.
    #[test]
    fn replay_line_is_the_ts_text() {
        let cases: &[(i64, f64, ReplayScope, &str)] = &[
            (
                2,
                180_000.0,
                ReplayScope::Inputs,
                "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 2 3 min ago on these exact inputs; ignored files and the environment are not compared: tsc --noEmit",
            ),
            (
                1,
                -5.0,
                ReplayScope::Tree,
                "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 0 min ago on this exact tree; ignored files and the environment are not compared: x",
            ),
            (
                1,
                30_000.0,
                ReplayScope::Tree,
                "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 1 min ago on this exact tree; ignored files and the environment are not compared: x",
            ),
            (
                1,
                90_000.0,
                ReplayScope::Tree,
                "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 2 min ago on this exact tree; ignored files and the environment are not compared: x",
            ),
            (
                1,
                29_999.0,
                ReplayScope::Tree,
                "overbridge check: REPLAY of a failure, not a new run (--force reruns it): exit 1 0 min ago on this exact tree; ignored files and the environment are not compared: x",
            ),
        ];

        for (exit, age, scope, expected) in cases {
            let command = expected.rsplit(": ").next().unwrap();
            assert_eq!(replay_line(*exit, *age, *scope, command), *expected);
        }
    }

    /// Recorded from `checkKind` in `src/check-pass.ts`.
    #[test]
    fn check_kind_matches_ts() {
        let cases: &[(&str, &str)] = &[
            ("tsc --noEmit", "typecheck"),
            ("nx run web:typecheck", "typecheck"),
            ("oxlint src", "lint"),
            ("vitest run src/a.test.ts", "test"),
            ("bun test x", "test"),
            ("pnpm build", "build"),
            ("bun install", "other"),
            ("cargo check -p x", "typecheck"),
            ("cargo clippy", "lint"),
            ("cargo fmt --check", "lint"),
            ("TSC", "typecheck"),
            ("just lint-all", "lint"),
            ("contest", "other"),
            ("cargo test", "test"),
            ("latest", "other"),
            ("make bundle", "build"),
            ("spec_helper", "other"),
            ("specs", "other"),
            ("test-utils", "test"),
            ("retest", "other"),
            ("prettier --check .", "lint"),
            ("pytest -q", "test"),
            ("mypy .", "typecheck"),
            ("İtest", "test"),
            ("go vet ./..", "other"),
        ];

        for (command, kind) in cases {
            assert_eq!(check_kind(command), *kind, "{command}");
        }
    }

    #[rstest]
    #[case(1, "vitest run a.ts", "test")]
    #[case(1, "tsc", "typecheck")]
    #[case(75, "vitest run a.ts", "queue")]
    #[case(124, "vitest run a.ts", "timeout")]
    #[case(127, "tsc", "typecheck")]
    #[case(128, "vitest run a.ts", "killed")]
    #[case(137, "vitest run a.ts", "killed")]
    #[case(143, "tsc", "killed")]
    fn failure_kind_prefers_what_stopped_the_run(
        #[case] code: i64,
        #[case] command: &str,
        #[case] kind: &str,
    ) {
        assert_eq!(failure_kind(code, command), kind);
    }

    #[test]
    fn the_failure_marker_names_the_kind_and_a_replay() {
        assert_eq!(
            failure_marker("lint", false),
            "overbridge check failed [lint]"
        );
        assert_eq!(
            failure_marker("test", true),
            "overbridge check failed [test unchanged]"
        );
    }

    #[test]
    fn the_tail_limits_are_the_ts_ones() {
        assert_eq!((TAIL_LINES, TAIL_CHARS, KEPT_PASSES), (40, 4_000, 500));
        assert_eq!(
            (FAILURE_MAX_AGE_MS, TEST_FAILURE_MAX_AGE_MS),
            (600_000.0, 120_000.0)
        );
    }

    /// Recorded from `refsIn` in `src/check-pass.ts`.
    #[test]
    fn refs_in_matches_ts() {
        let cases: &[(&str, &[&str])] = &[
            ("vitest run --changed origin/main", &["origin/main"]),
            ("nx affected -t lint --base=origin/main", &["origin/main"]),
            ("nx affected -t lint --base main", &["main"]),
            ("vitest run --changed", &[]),
            ("vitest run --changed --reporter dot", &[]),
            ("just lint", &[]),
            ("vitest run --changed=origin/main", &["origin/main"]),
            ("vitest run --since origin/main", &["origin/main"]),
            ("nx affected --base='origin/main'", &["origin/main"]),
            (
                "nx affected --base=origin/main --since origin/main",
                &["origin/main"],
            ),
            ("  a   origin/x origin/a   ", &["origin/a", "origin/x"]),
            ("--base=", &[]),
            ("--base ", &[]),
            ("--base '\"main\"'", &["main"]),
            ("x origin/a;b origin/ok", &["origin/ok"]),
            ("origin/ \"origin/q\"", &["origin/", "origin/q"]),
            ("--changed=origin/b --base -x origin/b", &["origin/b"]),
            ("foo=origin/z --since=v1", &["origin/z", "v1"]),
            ("--changedx=origin/y", &["origin/y"]),
            ("é origin/é", &[]),
        ];

        for (command, expected) in cases {
            assert_eq!(refs_in(command), *expected, "{command:?}");
        }
    }

    #[rstest]
    #[case("vitest run --changed origin/main", true)]
    #[case("nx affected --base main", true)]
    #[case("nx affected --related x", true)]
    #[case("cmd --since=v1", true)]
    #[case("cmd =origin", true)]
    #[case("cmd --baseline", false)]
    #[case("just lint", false)]
    fn reads_a_ref_matches_the_ts_pattern(#[case] command: &str, #[case] expected: bool) {
        assert_eq!(reads_a_ref(command), expected);
    }

    /// Recorded from `refStamp` in `src/check-pass.ts`.
    #[test]
    fn ref_stamp_is_the_ts_digest() {
        let cases: &[RefCase<'_>] = &[
            (
                "t1",
                "vitest run --changed origin/main",
                &[("origin/main", "c1")],
                Some("t1+refs:3034c53202319cd40a21de3238c3185133ff314e8b3713837ee71aa68eea8d36"),
            ),
            (
                "t1",
                "nx affected --base=origin/main --since main",
                &[("origin/main", "c1"), ("main", "c2")],
                Some("t1+refs:877c29ecc276ed674cb91b4c718be15569e3d86943d5964c74552829b1f4c313"),
            ),
            ("t1", "vitest run --changed origin/gone", &[], None),
            ("t1", "just lint", &[], None),
        ];

        for (tree, command, refs, expected) in cases {
            let resolve = |res: &str| {
                refs.iter()
                    .find(|(name, _)| *name == res)
                    .map(|(_, val)| (*val).to_owned())
            };
            assert_eq!(
                ref_stamp(tree, command, &resolve).as_deref(),
                *expected,
                "{command}"
            );
        }
    }

    #[test]
    fn a_moved_ref_or_tree_is_another_stamp() {
        let cmd = "vitest run --changed origin/main";
        let at = |sha: &'static str| move |_: &str| Some(sha.to_owned());

        assert_eq!(
            ref_stamp("t1", cmd, &at("c1")),
            ref_stamp("t1", cmd, &at("c1"))
        );
        assert_ne!(
            ref_stamp("t1", cmd, &at("c1")),
            ref_stamp("t1", cmd, &at("c2"))
        );
        assert_ne!(
            ref_stamp("t1", cmd, &at("c1")),
            ref_stamp("t2", cmd, &at("c1"))
        );
    }
}
