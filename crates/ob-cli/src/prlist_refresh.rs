//! `overbridge prs refresh` and `reviews refresh`: read the PR lists.
//!
//! The cache and the log line are byte for byte what JavaScript would print. These stop the refresh
//! before the cache is written: a reply of an unexpected shape, a number JavaScript prints
//! differently, a cache file of an odd shape, a gate pattern or check name `regress` cannot judge
//! as JavaScript does, a notifications reply that is no clear answer, and a feed that names PRs
//! while a server runs. CI gates, webhook hints and the notifications probe come from `ob-prlist`, the code `obd` shares.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ob_config::{RootLayers, load_root_layers};
use ob_prlist::{Lookup, NotifAnswer, NotifState, NotifVerdict, RestReply, Reuse, split_reuse};
use regress::Regex;
use serde_json::{Map, Value};

use crate::env::Env;
use crate::prlist_rows::{
    MAX_PAGE_SIZE, Probe, REVIEW_PAGE_SIZE, detail_command, filter_orgs, is_index, iso,
    linked_checks, linked_command, merge_rows, page_size_for, parse_probe, probe_command,
    review_detail_command, review_search, rows_from_details, rows_from_reviews, search_command,
    search_from_graphql, search_query,
};
use crate::prlist_status::Bad;
use crate::refresh::{Asked, Exit, Server, ask};
use crate::worklist_board::js_trim;
use crate::worklist_values::Values;

type Obj = Map<String, Value>;

/// The limit on a command run on its own.
const SYNC_LIMIT: Duration = Duration::from_mins(15);

/// The limit on each of the overlapping calls.
const ASYNC_LIMIT: Duration = Duration::from_secs(30);

/// A list whose probe has not changed is still read in full this often.
const FULL_MAX_AGE_MS: i64 = 10 * 60_000;

/// PRs per detail call.
const PRS_PER_CALL: usize = 4;
/// Detail calls at once.
const PARALLEL_CALLS: usize = 4;

/// How long the signed-in login is kept.
const USER_TTL_MS: i64 = 3_600_000;

/// The largest integer a JavaScript number holds exactly.
const SAFE: i64 = 9_007_199_254_740_991;

type Save<'a> = &'a dyn Fn(&Value) -> Result<(), String>;

pub struct Held<'a> {
    pub old: Option<Value>,
    pub save: Save<'a>,
}

impl std::fmt::Debug for Held<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Held").finish_non_exhaustive()
    }
}

/// Which list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Prs,
    Reviews,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Prs => "prs",
            Self::Reviews => "reviews",
        }
    }
}

/// What a finished `gh` call printed, trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub ok: bool,
    /// The exit code; none for a call a signal ended.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The process boundary: tests inject a fake.
pub trait Gh: Sync {
    /// Run `cmd`, killing it after `limit`. None when the program cannot be started.
    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done>;

    /// Run `cmd` with `dir` as its working directory, killing it after `limit`; a fake that ignores the folder needs no override.
    fn run_in(&self, cmd: &[String], _dir: &Path, limit: Duration) -> Option<Done> {
        self.run(cmd, limit)
    }

    /// The environment variable `key`, if it is set.
    fn var(&self, key: &str) -> Option<String>;

    /// Milliseconds since the epoch.
    fn now(&self) -> i64;
}

/// Runs the command with this process's `PATH`, every call time-limited.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandGh;

impl Gh for CommandGh {
    fn var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|data| i64::try_from(data.as_millis()).ok())
            .unwrap_or_default()
    }

    fn run(&self, cmd: &[String], limit: Duration) -> Option<Done> {
        run_command(cmd, None, limit)
    }

    fn run_in(&self, cmd: &[String], dir: &Path, limit: Duration) -> Option<Done> {
        run_command(cmd, Some(dir), limit)
    }
}

/// Run `cmd` (in `dir` when given), killing it after `limit`.
fn run_command(cmd: &[String], dir: Option<&Path>, limit: Duration) -> Option<Done> {
    let (program, args) = cmd.split_first()?;
    let mut command = Command::new(program);

    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(folder) = dir {
        command.current_dir(folder);
    }
    let mut child = command.spawn().ok()?;
    let (tx, rx) = mpsc::channel();

    if let Some(mut pipe) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            pipe.read_to_end(&mut buf).unwrap_or_default();
            tx.send((true, buf)).unwrap_or_default();
        });
    }

    if let Some(mut pipe) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            pipe.read_to_end(&mut buf).unwrap_or_default();
            tx.send((false, buf)).unwrap_or_default();
        });
    }
    let deadline = Instant::now()
        .checked_add(limit)
        .unwrap_or_else(Instant::now);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());

    for _ in 0..2 {
        let wait = deadline.saturating_duration_since(Instant::now());
        let Ok((is_stdout, buf)) = rx.recv_timeout(wait) else {
            child.kill().unwrap_or_default();
            drop(child.wait());

            return Some(Done {
                ok: false,
                code: Some(124),
                stdout: String::new(),
                stderr: format!("{program} timed out after {}s", limit.as_secs()),
            });
        };

        if is_stdout {
            stdout = buf;
        } else {
            stderr = buf;
        }
    }
    let code = child.wait().ok().and_then(|text_s| text_s.code());
    let said = String::from_utf8_lossy(&stderr);
    ob_meter::gh::spawned(program, args, code == Some(0), &said);

    Some(Done {
        ok: code == Some(0),
        code,
        stdout: js_trim(&String::from_utf8_lossy(&stdout)).to_owned(),
        stderr: js_trim(&String::from_utf8_lossy(&stderr)).to_owned(),
    })
}

fn call(gh: &dyn Gh, cmd: &[String], limit: Duration) -> Result<Done, Bad> {
    gh.run(cmd, limit).ok_or(Bad::Unsupported)
}

/// The first line of stderr, or of stdout when stderr is empty.
fn first_line(result: &Done) -> &str {
    let text = if result.stderr.is_empty() {
        &result.stdout
    } else {
        &result.stderr
    };

    js_trim(text).split('\n').next().unwrap_or("")
}

/// The first line of the output, or `exit <code>` when there is none.
fn failure(result: &Done) -> Result<String, Bad> {
    match first_line(result) {
        "" => Ok(format!("exit {}", result.code.ok_or(Bad::Unsupported)?)),
        line => Ok(line.to_owned()),
    }
}

/// The reply's body decides, since `gh api graphql` exits 1 when any node errors yet prints the data.
fn reply<Item>(
    result: &Done,
    parse: impl Fn(&str) -> Result<Item, Bad>,
    step: Option<&str>,
) -> Result<Item, Bad> {
    match parse(&result.stdout) {
        Err(Bad::Error(_)) if !result.ok => Err(Bad::Error(format!(
            "gh api graphql failed: {}{}",
            failure(result)?,
            step.map_or_else(String::new, |text_s| format!(" ({text_s})"))
        ))),
        other => other,
    }
}

fn read_probe(gh: &dyn Gh, query: &str) -> Result<Probe, Bad> {
    reply(
        &call(gh, &probe_command(query), SYNC_LIMIT)?,
        parse_probe,
        None,
    )
}

/// GitHub answers a busy moment with a 502 or 504, so a failed call is tried once more.
fn detail_rows(gh: &dyn Gh, ids: &[String]) -> Result<Vec<Value>, Bad> {
    let once = || {
        reply(
            &call(gh, &detail_command(ids), ASYNC_LIMIT)?,
            rows_from_details,
            Some("details"),
        )
    };

    match once() {
        Err(Bad::Error(why)) if !ob_meter::gh::is_rate_limited(&why) => once(),
        other => other,
    }
}

/// One search for the ids, then the details four at a time, four calls at once, in search order.
fn read_my_prs(
    gh: &dyn Gh,
    orgs: &[String],
    page_size: usize,
    now: i64,
) -> Result<Vec<Value>, Bad> {
    let command = search_command(orgs, page_size, now).ok_or(Bad::Unsupported)?;
    let found = reply(
        &call(gh, &command, ASYNC_LIMIT)?,
        search_from_graphql,
        Some("search"),
    )?;
    let parts: Vec<&[String]> = found.ids.chunks(PRS_PER_CALL).collect();
    let mut rows = Vec::new();

    for wave in parts.chunks(PARALLEL_CALLS) {
        let done: Vec<Result<Vec<Value>, Bad>> = std::thread::scope(|text_s| {
            let mut started = Vec::new();

            for part in wave {
                started.push(text_s.spawn(move || detail_rows(gh, part)));
            }

            started
                .into_iter()
                .map(|handle| handle.join().unwrap_or(Err(Bad::Unsupported)))
                .collect()
        });

        for part in done {
            rows.extend(part?);
        }
    }
    rows.extend(found.merged);

    Ok(rows)
}

/// The owners the reviews list searches one at a time; no orgs means one search over every owner.
fn review_orgs(orgs: &[String]) -> Vec<Option<&str>> {
    if orgs.is_empty() {
        vec![None]
    } else {
        orgs.iter().map(|opts| Some(opts.as_str())).collect()
    }
}

/// The rows `reuse` keeps and the details of those it does not, for every owner.
fn read_reviews(
    gh: &dyn Gh,
    orgs: &[String],
    login: &str,
    reuse: Reuse,
) -> Result<Vec<Value>, Bad> {
    let mut lists = vec![reuse.kept];

    for ids in reuse.ids.chunks(REVIEW_PAGE_SIZE) {
        let result = call(gh, &review_detail_command(ids), SYNC_LIMIT)?;

        if !result.ok {
            return Err(Bad::Error(format!(
                "gh api graphql failed: {}",
                first_line(&result)
            )));
        }
        lists.push(rows_from_reviews(&result.stdout, login)?);
    }

    let mut rows = filter_orgs(merge_rows(lists)?, orgs)?;
    add_linked(gh, &mut rows);

    Ok(rows)
}

fn linked_reply(gh: &dyn Gh, query: &str) -> Value {
    call(gh, &linked_command(query), ASYNC_LIMIT)
        .ok()
        .and_then(|done| serde_json::from_str(&done.stdout).ok())
        .unwrap_or_default()
}

fn add_linked(gh: &dyn Gh, rows: &mut [Value]) {
    let mut lookup = Lookup::new(rows);
    while let Some(query) = lookup.query() {
        lookup.read(&linked_reply(gh, &query));
    }
    lookup.attach(rows, &linked_checks);
}

/// Who `gh` is signed in as, kept per account for an hour in `values.json`.
fn github_login(gh: &dyn Gh, values: &Values, now: i64) -> Result<String, Bad> {
    let stamp = values.account_stamp(&|key| gh.var(key));
    let cmd: Vec<String> = ["gh", "api", "user", "--jq", ".login"]
        .map(str::to_owned)
        .to_vec();
    let mut failed = String::new();
    let mut unrunnable = false;
    let found = values.cached(&format!("gh:user:{stamp}"), USER_TTL_MS, now, || {
        let Some(who) = gh.run(&cmd, SYNC_LIMIT) else {
            unrunnable = true;

            return None;
        };

        first_line(&who).clone_into(&mut failed);

        who.ok
            .then_some(who.stdout)
            .filter(|text_s| !text_s.is_empty())
    });

    if unrunnable {
        return Err(Bad::Unsupported);
    }

    found.filter(|text_s| !text_s.is_empty()).ok_or_else(|| {
        Bad::Error(format!(
            "gh api user failed: {}",
            if failed.is_empty() {
                "gh printed nothing"
            } else {
                &failed
            }
        ))
    })
}

/// JavaScript truthiness.
fn truthy(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(second) => *second,
        Value::Number(num) => num.as_f64().is_some_and(|file| file != 0.0),
        Value::String(text_s) => !text_s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Whether JavaScript prints the value as `serde_json` does: no float, no integer past a double, no key it lists first.
fn plain(val: &Value) -> bool {
    match val {
        Value::Number(num) => num.as_i64().is_some_and(|idx| idx.abs() <= SAFE),
        Value::Array(arg) => arg.iter().all(plain),
        Value::Object(opts) => opts
            .iter()
            .all(|(key_k, val)| !is_index(key_k) && plain(val)),
        Value::Null | Value::Bool(_) | Value::String(_) => true,
    }
}

/// Stamped, and neither an interval old nor an interval ahead of `now`.
fn is_young(at: Option<i64>, now: i64, interval: i64) -> bool {
    at.is_some_and(|at| now.saturating_sub(at) < interval && at.saturating_sub(now) <= interval)
}

/// Whether a cached row's `seenAt` is unset or a string on a row that has a string `url`.
fn seen_row_ok(row: &Value) -> bool {
    row.as_object().is_some_and(|row| {
        row.get("seenAt").is_none_or(|text_s| {
            !truthy(text_s) || (text_s.is_string() && row.get("url").is_some_and(Value::is_string))
        })
    })
}

/// The cache, or the empty one; an odd shape is an error.
fn read_old(held: Option<Value>) -> Result<Obj, Bad> {
    let empty = || {
        let mut opts = Obj::new();

        opts.insert("at".into(), Value::from(0));
        opts.insert("rows".into(), Value::Array(Vec::new()));

        opts
    };
    let Some(held) = held else {
        return Ok(empty());
    };
    let Value::Object(old) = held else {
        return Err(Bad::Unsupported);
    };
    let rows = old.get("rows").and_then(Value::as_array);
    let ints = |key_k: &str| old.get(key_k).is_none_or(Value::is_i64);
    let strings = |key_k: &str| old.get(key_k).is_none_or(Value::is_string);
    let seen_ok = rows.is_some_and(|rows| rows.iter().all(seen_row_ok));

    if seen_ok
        && ints("at")
        && ints("fullAt")
        && strings("error")
        && strings("signature")
        && plain(&Value::Object(old.clone()))
    {
        Ok(old)
    } else {
        Err(Bad::Unsupported)
    }
}

/// The ISO time each URL's row was first listed, from the cached rows.
fn seen_of(rows: &[Value]) -> HashMap<String, String> {
    rows.iter()
        .filter_map(|result| {
            let seen = result
                .get("seenAt")
                .filter(|text_s| truthy(text_s))?
                .as_str()?;

            Some((result.get("url")?.as_str()?.to_owned(), seen.to_owned()))
        })
        .collect()
}

/// Each row with its first sighting, kept from the cached rows for a URL already listed.
fn carry_seen_at(rows: Vec<Value>, previous: &[Value], now: &str) -> Vec<Value> {
    let seen = seen_of(previous);

    rows.into_iter()
        .map(|mut result| {
            let url = result.get("url").and_then(Value::as_str).unwrap_or("");
            let at = seen.get(url).map_or(now, String::as_str).to_owned();

            if let Value::Object(opts) = &mut result {
                opts.insert("seenAt".into(), Value::String(at));
            }

            result
        })
        .collect()
}

/// Puts a gated row back to pending.
fn ungate(row: Value) -> Value {
    let Value::Object(opts) = row else {
        return row;
    };

    if !opts.get("gated").is_some_and(truthy) {
        return Value::Object(opts);
    }
    let mut out: Obj = opts
        .into_iter()
        .filter(|(key_k, _)| key_k != "gated")
        .collect();

    out.insert("ci".into(), Value::String("pending".to_owned()));

    Value::Object(out)
}

/// The `slug#number` of each PR URL, lower-cased.
fn watched_keys(urls: &[&str]) -> Result<BTreeSet<String>, Bad> {
    if !urls.iter().all(|url| url.is_ascii()) {
        return Err(Bad::Unsupported);
    }

    Ok(urls.iter().copied().collect::<ob_ids::WatchKeys>().into())
}

/// The conditional-read validators and poll times of `<meta>/notif-probe.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Notif {
    etag: Option<String>,
    last_modified: Option<String>,
    next_at: i64,
    retry_at: i64,
    real_at: i64,
    seen: Vec<(String, String)>,
}

impl Notif {
    fn read(path: &Path) -> Result<Self, Bad> {
        let empty = Self {
            etag: None,
            last_modified: None,
            next_at: 0,
            retry_at: 0,
            real_at: 0,
            seen: Vec::new(),
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(empty);
        };
        let text = String::from_utf8(bytes).ok().ok_or(Bad::Unsupported)?;
        let raw = match crate::prlist_rows::parse_json(&text) {
            Ok(Value::Object(opts)) => opts,
            Ok(_) | Err(Bad::Error(_)) => return Ok(empty),
            Err(Bad::Unsupported) => return Err(Bad::Unsupported),
        };
        let number = |key_k: &str, dflt: i64| match raw.get(key_k) {
            Some(Value::Number(num)) => num
                .as_i64()
                .filter(|idx| idx.abs() <= SAFE)
                .ok_or(Bad::Unsupported),
            _ => Ok(dflt),
        };
        let text = |key_k: &str| raw.get(key_k).and_then(Value::as_str).map(str::to_owned);
        let seen: Vec<(String, String)> =
            raw.get("seen")
                .and_then(Value::as_object)
                .map_or_else(Vec::new, |opts| {
                    opts.iter()
                        .filter_map(|(key_k, val)| Some((key_k.clone(), val.as_str()?.to_owned())))
                        .collect()
                });

        if seen.iter().any(|(key_k, _)| is_index(key_k)) {
            return Err(Bad::Unsupported);
        }

        Ok(Self {
            etag: text("etag"),
            last_modified: text("lastModified"),
            next_at: number("nextAt", 0)?,
            retry_at: number("retryAt", 0)?,
            real_at: number("realAt", 0)?,
            seen,
        })
    }

    /// Compact JSON, readable by the owner alone.
    fn write(&self, path: &Path) -> bool {
        let mut opts = Obj::new();

        if let Some(err) = &self.etag {
            opts.insert("etag".into(), Value::String(err.clone()));
        }

        if let Some(msg) = &self.last_modified {
            opts.insert("lastModified".into(), Value::String(msg.clone()));
        }
        opts.insert("nextAt".into(), Value::from(self.next_at));
        opts.insert("retryAt".into(), Value::from(self.retry_at));
        opts.insert("realAt".into(), Value::from(self.real_at));
        opts.insert(
            "seen".into(),
            Value::Object(
                self.seen
                    .iter()
                    .map(|(key_k, val)| (key_k.clone(), Value::String(val.clone())))
                    .collect(),
            ),
        );
        let Ok(mut text) = serde_json::to_string(&Value::Object(opts)) else {
            return false;
        };

        text.push('\n');

        write_file(path, &text, Some(0o600))
    }
}

/// A temp file renamed over `path`.
fn write_file(path: &Path, text: &str, mode: Option<u32>) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    std::fs::create_dir_all(dir).is_ok()
        && mode
            .map_or_else(
                || ob_fs::write_atomic(path, text.as_bytes()),
                |msg| ob_fs::write_atomic_mode(path, text.as_bytes(), msg),
            )
            .is_ok()
}

/// What the root config says that a refresh reads.
struct Config {
    orgs: Vec<String>,
    conditional_poll: bool,
    webhooks: bool,
    /// `watch.reconcile-minutes`, in milliseconds.
    reconcile_ms: f64,
    /// Some layer sets `ci.gates`: only then are rows gated, otherwise a gated row is only put back to pending.
    has_gates: bool,
    layers: RootLayers,
}

/// The root config, or [`Bad::Unsupported`] for what this does not judge.
fn config(env: &Env) -> Result<Config, Bad> {
    let layers = load_root_layers(&env.root.join("config.yml"))
        .ok()
        .ok_or(Bad::Unsupported)?;
    let json = layers.to_json();
    let orgs = json
        .get("githubOrgs")
        .and_then(Value::as_array)
        .ok_or(Bad::Unsupported)?
        .iter()
        .map(|opts| opts.as_str().map(str::to_owned).ok_or(Bad::Unsupported))
        .collect::<Result<Vec<_>, _>>()?;
    let layer_list =
        std::iter::once(json.get("defaults")).chain(["owners", "repos"].iter().flat_map(|key_k| {
            json.get(*key_k)
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|msg| msg.values().map(Some))
        }));
    let mut has_gates = false;

    for layer in layer_list.flatten() {
        let gates = layer.get("ci").and_then(|ch| ch.get("gates"));

        if gates.is_some_and(|guard| guard.as_array().is_none()) {
            return Err(Bad::Unsupported);
        }

        has_gates |= gates
            .and_then(Value::as_array)
            .is_some_and(|arg| !arg.is_empty());
    }
    let watch = json.get("watch").ok_or(Bad::Unsupported)?;
    let conditional_poll = watch
        .get("conditionalPoll")
        .and_then(Value::as_bool)
        .ok_or(Bad::Unsupported)?;
    let webhooks = watch
        .get("webhooks")
        .and_then(|ws| ws.get("enabled"))
        .and_then(Value::as_bool)
        .ok_or(Bad::Unsupported)?;
    let minutes = watch
        .get("reconcileMinutes")
        .and_then(Value::as_f64)
        .filter(|msg| msg.is_finite() && (0.0..=1_440.0).contains(msg))
        .ok_or(Bad::Unsupported)?;

    Ok(Config {
        orgs,
        conditional_poll,
        webhooks,
        reconcile_ms: minutes * 60_000.0,
        has_gates,
        layers,
    })
}

/// The reply of `gh api --include`: the status line, the headers (names lower-cased) and the body.
fn parse_reply(out: &str) -> Option<RestReply> {
    let text = out.replace('\r', "");
    let (head, body) = text
        .split_once("\n\n")
        .map_or((text.as_str(), ""), |(handle, second)| (handle, second));
    let mut lines = head.split('\n');
    let first = lines.next().unwrap_or("");
    let status = first
        .strip_prefix("HTTP/")?
        .split_whitespace()
        .nth(1)
        .filter(|text_s| text_s.len() == 3 && text_s.bytes().all(|second| second.is_ascii_digit()))?
        .parse::<u16>()
        .ok()?;
    let headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;

            (!name.is_empty()).then(|| (js_trim(name).to_lowercase(), js_trim(value).to_owned()))
        })
        .collect();

    Some(RestReply {
        status,
        headers,
        body: body.to_owned(),
    })
}

fn notif_command(state: &NotifState) -> Vec<String> {
    let (path, headers) = ob_prlist::notif_request(state);
    let mut cmd: Vec<String> = ["gh", "api", "--include"]
        .iter()
        .map(|text_s| (*text_s).to_owned())
        .collect();

    cmd.push(path.trim_start_matches('/').to_owned());

    for (name, value) in headers {
        let name = if name == "if-none-match" {
            "If-None-Match"
        } else {
            "If-Modified-Since"
        };

        cmd.push("-H".to_owned());
        cmd.push(format!("{name}: {value}"));
    }

    cmd
}

fn to_state(num: &Notif) -> Result<NotifState, Bad> {
    let ms = |val: i64| u64::try_from(val).ok().ok_or(Bad::Unsupported);

    Ok(NotifState {
        etag: num.etag.clone(),
        last_modified: num.last_modified.clone(),
        next_at: ms(num.next_at)?,
        retry_at: ms(num.retry_at)?,
        real_at: ms(num.real_at)?,
        seen: num.seen.iter().cloned().collect::<BTreeMap<_, _>>(),
    })
}

/// The state back in file order: what was seen before, then the PRs the feed named now.
fn from_state(text_s: &NotifState, before: &Notif, named: &[String]) -> Result<Notif, Bad> {
    let int = |val: u64| i64::try_from(val).ok().ok_or(Bad::Unsupported);
    let mut seen: Vec<(String, String)> = before
        .seen
        .iter()
        .filter_map(|(key_k, _)| Some((key_k.clone(), text_s.seen.get(key_k)?.clone())))
        .collect();

    for key in named {
        if let Some(val) = text_s.seen.get(key)
            && !seen.iter().any(|(key_k, _)| key_k == key)
        {
            seen.push((key.clone(), val.clone()));
        }
    }

    Ok(Notif {
        etag: text_s.etag.clone(),
        last_modified: text_s.last_modified.clone(),
        next_at: int(text_s.next_at)?,
        retry_at: int(text_s.retry_at)?,
        real_at: int(text_s.real_at)?,
        seen,
    })
}

/// What the notification feed says about the open PRs in `old`: none when it cannot say (off,
/// backing off, PRs it cannot match); an answer that is not clear is an error.
fn notif_verdict(
    gh: &dyn Gh,
    old: &Obj,
    cfg: &Config,
    state: &Notif,
    now: i64,
) -> Result<Option<(NotifAnswer, Notif)>, Bad> {
    let open: Vec<&Value> = old
        .get("rows")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |arg| arg.iter().collect())
        .into_iter()
        .filter(|result| !result.get("merged").is_some_and(truthy))
        .collect();
    let urls: Vec<&str> = open
        .iter()
        .map(|result| result.get("url").and_then(Value::as_str).unwrap_or(""))
        .collect();

    if !cfg.conditional_poll || open.is_empty() || now < state.retry_at {
        return Ok(None);
    }

    let watched = watched_keys(&urls)?;

    if watched.len() < open.len() {
        return Ok(None);
    }
    let before = to_state(state)?;
    let now_u = u64::try_from(now).ok().ok_or(Bad::Unsupported)?;

    if now < state.next_at {
        return Ok(Some((NotifAnswer::Unchanged(before), state.clone())));
    }
    let done = call(gh, &notif_command(&before), SYNC_LIMIT)?;
    let Some(reply) = parse_reply(&done.stdout) else {
        return Err(Bad::Unsupported);
    };

    match ob_prlist::judge_notifs(&reply, &before, &watched, now_u) {
        NotifVerdict::Unusable(_) => Err(Bad::Unsupported),
        NotifVerdict::Answer(answer) => {
            let named: Vec<String> = match &answer {
                NotifAnswer::Changed { prs, .. } => prs.clone(),
                NotifAnswer::Unchanged(_) => Vec::new(),
            };
            let kept = from_state(answer.state(), state, &named)?;

            Ok(Some((answer, kept)))
        }
    }
}

/// The rows with each repo's CI gates applied, or a gated row put back to pending when no layer names any.
fn with_gates(env: &Env, cfg: &Config, rows: Vec<Value>) -> Result<Vec<Value>, Bad> {
    if !cfg.has_gates {
        return Ok(rows.into_iter().map(ungate).collect());
    }
    let named = |result: &Value| {
        result
            .get("pending")
            .and_then(Value::as_array)
            .is_some_and(|pred| {
                pred.iter()
                    .any(|num| num.as_str().is_some_and(|text_s| !text_s.is_ascii()))
            })
    };

    if rows.iter().any(named) {
        return Err(Bad::Unsupported);
    }
    let refused = Cell::new(false);
    let lookup = ob_config::gate_lookup(&cfg.layers, &env.root, |pattern| {
        let compiled = pattern
            .is_ascii()
            .then(|| Regex::with_flags(pattern, ob_config::gate_flags(pattern)).ok())
            .flatten();

        refused.set(refused.get() || compiled.is_none());

        compiled.map(Rc::new)
    });
    let gated = ob_prlist::gate_rows(&rows, lookup, |re: &Rc<Regex>, name| {
        re.find(name).is_some()
    });

    if refused.get() {
        return Err(Bad::Unsupported);
    }

    Ok(gated)
}

/// The cache to write, and what to log.
fn refresh(env: &Env, gh: &dyn Gh, kind: Kind, force: bool, held: Held<'_>) -> Result<String, Bad> {
    let now = gh.now();
    let save = held.save;
    let cfg = config(env)?;
    let meta = env.meta();
    let old = read_old(held.old)?;
    let notif_path = meta.join("notif-probe.json");
    let state = Notif::read(&notif_path)?;
    let values = Values::new(&meta);
    let old_rows: Vec<Value> = old
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let now_iso = iso(now).ok_or(Bad::Unsupported)?;
    let full_at = old.get("fullAt").and_then(Value::as_i64);
    let now_ms = u64::try_from(now).ok().ok_or(Bad::Unsupported)?;
    // webhook deliveries the server received since the last read: each is a change, whatever the feed says
    let hinted = kind == Kind::Prs && cfg.webhooks && ob_prlist::take_hints(&meta, now_ms) > 0;
    let notif = if kind == Kind::Prs
        && !force
        && !hinted
        && old.get("error").is_none()
        && full_at.is_some()
    {
        notif_verdict(gh, &old, &cfg, &state, now)?
    } else {
        None
    };

    if let Some((answer, kept)) = &notif {
        let quiet = matches!(answer, NotifAnswer::Unchanged(_))
            && within(now.saturating_sub(state.real_at), cfg.reconcile_ms)
            && full_at.is_some_and(|file| now.saturating_sub(file) < FULL_MAX_AGE_MS);

        if quiet {
            if !kept.write(&notif_path) {
                return Err(Bad::Unsupported);
            }
            let stand = Stored::stand(stamped(old, now, None), now);

            return store(env, &cfg, kind, stand, save);
        }

        // the server holds caches for the PRs the feed named, and dropping them is a call to its socket that is not made here
        let named = matches!(answer, NotifAnswer::Changed { prs, .. } if !prs.is_empty());

        if named
            && gh
                .var("OVERBRIDGE_NO_SERVER")
                .is_none_or(|val| val.is_empty())
        {
            return Err(Bad::Unsupported);
        }
    }
    let changed = matches!(&notif, Some((NotifAnswer::Changed { .. }, _)));

    let read = || -> Result<Obj, Bad> {
        let login = match kind {
            Kind::Reviews => Some(github_login(gh, &values, now)?),
            Kind::Prs => None,
        };
        let probes = read_probes(gh, &cfg.orgs, login.as_deref())?;
        let signature = probes
            .iter()
            .map(|pred| pred.signature.as_str())
            .collect::<Vec<_>>()
            .join("\n--\n");

        // whether what was read last may be built on
        let current = !force
            && !hinted
            && !changed
            && old.get("error").is_none()
            && is_young(full_at, now, FULL_MAX_AGE_MS);
        let old_signature = old.get("signature").and_then(Value::as_str);

        if current && old_signature == Some(signature.as_str()) {
            return Ok(stamped(old.clone(), now, login.as_deref()));
        }
        let same_login =
            login.is_some() && old.get("login").and_then(Value::as_str) == login.as_deref();
        let held = old_signature.filter(|_| current && same_login);
        let ask = ReadRows {
            orgs: &cfg.orgs,
            login: login.as_deref(),
            probes: &probes,
            old_rows: &old_rows,
            signature: held,
            now,
        };
        let rows = read_rows(gh, &ask)?;
        let rows = carry_seen_at(rows, &old_rows, &now_iso);
        // a partial read keeps the age of the last whole one, so every row is read again in time
        let cache = read_cache(now, rows, signature, held.and(full_at).unwrap_or(now));

        Ok(stamped(cache, now, login.as_deref()))
    };
    let cache = match read() {
        Ok(cache) => cache,
        Err(Bad::Unsupported) => return Err(Bad::Unsupported),
        Err(Bad::Error(message)) => {
            let mut failed = stamped(old.clone(), now, None);

            failed.insert("error".into(), Value::String(message));

            failed
        }
    };

    let stored = Stored {
        cache,
        now,
        after: Finish::Read(notif.map(|(_, kept)| kept)),
    };

    store(env, &cfg, kind, stored, save)
}

/// One probe per search: each owner's review requests for `login`, else the viewer's own PRs.
fn read_probes(gh: &dyn Gh, orgs: &[String], login: Option<&str>) -> Result<Vec<Probe>, Bad> {
    match login {
        None => Ok(vec![read_probe(gh, &search_query(orgs))?]),
        Some(me) => review_orgs(orgs)
            .into_iter()
            .map(|org| read_probe(gh, &review_search(me, org)))
            .collect(),
    }
}

/// The cache of one read.
fn read_cache(now: i64, rows: Vec<Value>, signature: String, full_at: i64) -> Obj {
    let mut cache = Obj::new();

    cache.insert("at".into(), Value::from(now));
    cache.insert("rows".into(), Value::Array(rows));
    cache.insert("signature".into(), Value::String(signature));
    cache.insert("fullAt".into(), Value::from(full_at));

    cache
}

/// What one read of the rows is asked.
struct ReadRows<'a> {
    orgs: &'a [String],
    /// The reviews list's login; none reads the viewer's own PRs.
    login: Option<&'a str>,
    probes: &'a [Probe],
    old_rows: &'a [Value],
    /// The signature `old_rows` were read under, to read only what moved since; none reads every row.
    signature: Option<&'a str>,
    now: i64,
}

/// The reviews of `login`, else the viewer's own PRs in a page sized from the probe.
fn read_rows(gh: &dyn Gh, ask: &ReadRows<'_>) -> Result<Vec<Value>, Bad> {
    ask.login.map_or_else(
        || {
            let size = ask.probes.first().map_or(MAX_PAGE_SIZE, |pred| {
                MAX_PAGE_SIZE.min(page_size_for(pred.count))
            });

            read_my_prs(gh, ask.orgs, size, ask.now)
        },
        |me| {
            let listed = ask
                .probes
                .iter()
                .flat_map(|pred| pred.found.iter().take(REVIEW_PAGE_SIZE));
            let reuse = split_reuse(listed, ask.signature, ask.old_rows);

            read_reviews(gh, ask.orgs, me, reuse)
        },
    )
}

/// `cache` read at `now`, with the reviews list's login when it has one.
fn stamped(mut cache: Obj, now: i64, login: Option<&str>) -> Obj {
    cache.insert("at".into(), Value::from(now));

    if let Some(me) = login {
        cache.insert("login".into(), Value::String(me.to_owned()));
    }

    cache
}

/// What `store` does after the cache.
enum Finish {
    /// The cache stands as it was (a quiet feed): nothing else is written.
    Stand,
    /// A read finished: the probe's state, if the feed was asked.
    Read(Option<Notif>),
}

/// Whether `elapsed` milliseconds is under `limit` (JavaScript compares the two as floats).
fn within(elapsed: i64, limit: f64) -> bool {
    crate::refresh::float(elapsed) < limit
}

/// What `store` writes: the cache, when it was read, and what follows it.
struct Stored {
    cache: Obj,
    now: i64,
    after: Finish,
}

impl Stored {
    /// `cache` as it stands, read at `now`: nothing follows it.
    const fn stand(cache: Obj, now: i64) -> Self {
        Self {
            cache,
            now,
            after: Finish::Stand,
        }
    }
}

/// Write the cache with its CI gates applied, then (after a read) the notification state, and say what to log.
fn store(
    env: &Env,
    cfg: &Config,
    kind: Kind,
    stored: Stored,
    save: Save<'_>,
) -> Result<String, Bad> {
    let (now, after) = (stored.now, stored.after);
    let mut cache = stored.cache;
    let meta = env.meta();
    let notif_path = meta.join("notif-probe.json");
    let rows: Vec<Value> = with_gates(
        env,
        cfg,
        cache
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
    )?;

    cache.insert("rows".into(), Value::Array(rows.clone()));
    let failed = cache.get("error").is_some();
    let message = cache
        .get("error")
        .and_then(Value::as_str)
        .filter(|err| !err.is_empty())
        .map(str::to_owned);

    save(&Value::Object(cache)).map_err(|why| Bad::Error(format!("not saved: {why}")))?;

    // after the read, so a failed or killed one leaves the notification unhandled and the next refresh sees it again
    if kind == Kind::Prs
        && !failed
        && let Finish::Read(probed) = after
    {
        let mut next = match probed {
            Some(state) => state,
            None => Notif::read(&notif_path)?,
        };

        next.real_at = now;

        if !next.write(&notif_path) {
            return Err(Bad::Unsupported);
        }
        ob_prlist::drop_hints(&meta);
    }
    let open = rows
        .iter()
        .filter(|result| !result.get("merged").is_some_and(truthy))
        .count();

    Ok(format!(
        "{}: {open} open PR(s){}",
        kind.name(),
        message.map_or_else(String::new, |msg| format!("; {msg}"))
    ))
}

/// What a refresh that could not run says: the cache is untouched.
const STOPPED: &str =
    "refresh stopped: a config, cache or reply has an unreadable shape. Nothing was written";

/// `overbridge prs refresh [--force]` and `reviews refresh [--force]` with the process boundary, the environment and the clock injected through `gh`.
///
/// The line to log comes back with the exit instead of through a callback. A refresh this cannot read exits 1 with a line saying so and writes nothing.
pub fn run_with(
    env: &Env,
    gh: &dyn Gh,
    kind: Kind,
    args: &[&str],
    held: Held<'_>,
) -> (Exit, Option<String>) {
    let force = match args {
        [] => false,
        ["--force"] => true,
        _ => {
            return (
                Exit::Code(1),
                Some(format!(
                    "overbridge: usage: overbridge {} [refresh [--force]{}]",
                    kind.name(),
                    if kind == Kind::Prs {
                        "|triage [--json] [--cached]"
                    } else {
                        ""
                    }
                )),
            );
        }
    };

    match refresh(env, gh, kind, force, held) {
        Ok(line) => (Exit::Code(0), Some(line)),
        Err(Bad::Unsupported) => (Exit::Code(1), Some(format!("{}: {STOPPED}", kind.name()))),
        Err(Bad::Error(message)) => (Exit::Code(1), Some(format!("{}: {message}", kind.name()))),
    }
}

/// `overbridge prs refresh` and `reviews refresh`.
pub fn run(
    env: &Env,
    kind: Kind,
    args: &[&str],
    server: &Server<'_>,
    log: &mut dyn FnMut(&str),
) -> Exit {
    let ready = (server.ready)();

    if ready.is_ok() && matches!(args, [] | ["--force"]) {
        let route = format!("/refresh/prlist/{}", kind.name());

        match ask(server, &route, !args.is_empty()) {
            Asked::Done => {
                log(&format!("{}: refreshed by the server", kind.name()));

                return Exit::Code(0);
            }
            Asked::Failed(why) => {
                log(&format!("{}: {why}", kind.name()));

                return Exit::Code(1);
            }
            Asked::NotServed => {}
        }
    }
    let old = match ready.and_then(|()| (server.list)(kind.name())) {
        Ok(old) => old,
        Err(why) => {
            log(&format!("{}: not saved: {why}", kind.name()));

            return Exit::Code(1);
        }
    };
    let save = |cache: &Value| (server.hand_list)(kind.name(), cache).map(drop);
    let held = Held { old, save: &save };
    let (exit, line) = run_with(env, &CommandGh, kind, args, held);

    if let Some(line) = line {
        log(&line);
    }

    exit
}
#[cfg(test)]
#[path = "prlist_refresh_tests.rs"]
mod tests;
