//! `overbridge prs refresh` and `reviews refresh`: read the PR lists into `<meta>/prlist-prs.json` and `prlist-reviews.json`.
//!
//! The twin of `refreshPrList` in `src/prlist-refresh.ts`. The cache and the log line are what TypeScript writes, byte for
//! byte. Anything TypeScript derives more from than this reads is left to it before the cache is written: a reply of an
//! unexpected shape, a number JavaScript prints differently, a
//! cache file of an odd shape, a gate pattern or check name `regress` cannot judge as JavaScript does, a notifications reply that
//! is no clear answer (TypeScript records the retry time and an engine error), and a feed that names PRs while a server runs
//! (TypeScript drops the server's caches for them over its socket). CI gates, webhook hints and the notifications probe are served
//! here through `ob-prlist`, the code `obd` shares.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ob_config::{RootLayers, load_root_layers};
use ob_prlist::{NotifAnswer, NotifState, NotifVerdict, RestReply};
use regress::Regex;
use serde_json::{Map, Value};

use crate::env::Env;
use crate::prlist_rows::{
    MAX_PAGE_SIZE, Probe, REVIEW_PAGE_SIZE, detail_command, filter_orgs, is_index, iso, merge_rows,
    page_size_for, parse_probe, probe_command, review_command, review_search, rows_from_details,
    rows_from_reviews, search_command, search_from_graphql, search_query,
};
use crate::prlist_status::Bad;
use crate::refresh::Exit;
use crate::worklist_board::js_trim;
use crate::worklist_values::Values;

type Obj = Map<String, Value>;

/// `RUN_TIMEOUT_MS`: what `run` allows a command.
const SYNC_LIMIT: Duration = Duration::from_mins(15);

/// `RUN_ASYNC_TIMEOUT_MS`: what `runAsync` allows each of the overlapping calls.
const ASYNC_LIMIT: Duration = Duration::from_secs(30);

/// `FULL_MAX_AGE_MS`: a list whose probe has not changed is still read in full this often.
const FULL_MAX_AGE_MS: i64 = 10 * 60_000;

/// `PRS_PER_CALL` and `PARALLEL_CALLS`.
const PRS_PER_CALL: usize = 4;
const PARALLEL_CALLS: usize = 4;

/// `USER_TTL_MS`: how long the signed-in login is kept.
const USER_TTL_MS: i64 = 3_600_000;

/// The largest integer a JavaScript number holds exactly.
const SAFE: i64 = 9_007_199_254_740_991;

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

/// What a finished `gh` call printed, trimmed as `run` in `src/util.ts` trims it.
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
        let (program, args) = cmd.split_first()?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .ok()?;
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
        let deadline = Instant::now() + limit;
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());

        for _ in 0..2 {
            let wait = deadline.saturating_duration_since(Instant::now());
            let Ok((is_stdout, buf)) = rx.recv_timeout(wait) else {
                child.kill().unwrap_or_default();
                match child.wait() {
                    Ok(_) | Err(_) => {}
                }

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

        Some(Done {
            ok: code == Some(0),
            code,
            stdout: js_trim(&String::from_utf8_lossy(&stdout)).to_owned(),
            stderr: js_trim(&String::from_utf8_lossy(&stderr)).to_owned(),
        })
    }
}

fn call(gh: &dyn Gh, cmd: &[String], limit: Duration) -> Result<Done, Bad> {
    gh.run(cmd, limit).ok_or(Bad::Unsupported)
}

/// `(r.stderr || r.stdout).trim().split("\n")[0]`.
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

/// `parseReply` and `readProbe`: the reply's body decides, since `gh api graphql` exits 1 when any node errors yet prints the data.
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

/// `readProbe`.
fn read_probe(gh: &dyn Gh, query: &str) -> Result<Probe, Bad> {
    reply(
        &call(gh, &probe_command(query), SYNC_LIMIT)?,
        parse_probe,
        None,
    )
}

/// `detailRows`: GitHub answers a busy moment with a 502 or 504, so a failed call is tried once more.
fn detail_rows(gh: &dyn Gh, ids: &[String]) -> Result<Vec<Value>, Bad> {
    let once = || {
        reply(
            &call(gh, &detail_command(ids), ASYNC_LIMIT)?,
            rows_from_details,
            Some("details"),
        )
    };

    match once() {
        Err(Bad::Error(_)) => once(),
        other => other,
    }
}

/// `readMyPrs`: one search for the ids, then the details four at a time, four calls at once, in search order.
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

/// `readReviews`: one search per owner.
fn read_reviews(
    gh: &dyn Gh,
    orgs: &[String],
    page_sizes: &[usize],
    login: &str,
) -> Result<Vec<Value>, Bad> {
    let mut lists = Vec::new();

    for (idx, org) in review_orgs(orgs).into_iter().enumerate() {
        let size = page_sizes.get(idx).copied().unwrap_or(REVIEW_PAGE_SIZE);
        let result = call(gh, &review_command(login, org, size), SYNC_LIMIT)?;

        if !result.ok {
            return Err(Bad::Error(format!(
                "gh api graphql failed: {}",
                first_line(&result)
            )));
        }
        lists.push(rows_from_reviews(&result.stdout, login)?);
    }

    filter_orgs(merge_rows(lists)?, orgs)
}

/// `githubLogin`: who `gh` is signed in as, kept per account for an hour in `values.json`.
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

    match found.filter(|text_s| !text_s.is_empty()) {
        Some(me) => Ok(me),
        None => Err(Bad::Error(format!(
            "gh api user failed: {}",
            if failed.is_empty() {
                "gh printed nothing"
            } else {
                &failed
            }
        ))),
    }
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
        _ => true,
    }
}

/// `isYoung`: stamped, and neither an interval old nor an interval ahead of `now`.
fn is_young(at: Option<i64>, now: i64, interval: i64) -> bool {
    at.is_some_and(|at| now - at < interval && at - now <= interval)
}

/// `readPrList`: the cache as TypeScript reads it, or the empty one; an odd shape is left to TypeScript.
fn read_old(path: &Path) -> Result<Obj, Bad> {
    let empty = || {
        let mut opts = Obj::new();

        opts.insert("at".into(), Value::from(0));
        opts.insert("rows".into(), Value::Array(Vec::new()));

        opts
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(empty());
    };
    let text = String::from_utf8(bytes).ok().ok_or(Bad::Unsupported)?;
    let Value::Object(old) = (match crate::prlist_rows::parse_json(&text) {
        Ok(val) => val,
        Err(Bad::Error(_)) => return Ok(empty()),
        Err(Bad::Unsupported) => return Err(Bad::Unsupported),
    }) else {
        return Err(Bad::Unsupported);
    };
    let rows = old.get("rows").and_then(Value::as_array);
    let ints = |key_k: &str| old.get(key_k).is_none_or(Value::is_i64);
    let strings = |key_k: &str| old.get(key_k).is_none_or(Value::is_string);
    let seen_ok = rows.is_some_and(|rows| {
        rows.iter().all(|result| {
            result.as_object().is_some_and(|result| {
                result.get("seenAt").is_none_or(|text_s| {
                    !truthy(text_s)
                        || (text_s.is_string() && result.get("url").is_some_and(Value::is_string))
                })
            })
        })
    });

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

/// `carrySeenAt`: each row with its first sighting, kept from the cached rows for a URL already listed.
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

/// `gateRow` with no gate: a gated row is pending again.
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

/// `watchedKeys`: the `slug#number` of each PR URL, lower-cased.
fn watched_keys(urls: &[&str]) -> Result<HashSet<String>, Bad> {
    let re = Regex::new(r"github\.com\/([^/]+\/[^/]+)\/pull\/(\d+)")
        .ok()
        .ok_or(Bad::Unsupported)?;
    let mut keys = HashSet::new();

    for url in urls {
        if !url.is_ascii() {
            return Err(Bad::Unsupported);
        }

        if let Some(msg) = re.find(url)
            && let (Some(slug), Some(number)) = (msg.group(1), msg.group(2))
        {
            keys.insert(format!(
                "{}#{}",
                url.get(slug).unwrap_or("").to_ascii_lowercase(),
                url.get(number).unwrap_or("")
            ));
        }
    }

    Ok(keys)
}

/// The conditional-read validators and poll times of `<meta>/notif-probe.json`, as `readNotifState` reads them.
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

    /// `writeJsonAtomic`: compact, readable by the owner alone.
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
        && match mode {
            Some(msg) => ob_fs::write_atomic_mode(path, text.as_bytes(), msg),
            None => ob_fs::write_atomic(path, text.as_bytes()),
        }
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

/// The reply of `gh api --include`: the status line, the headers (names lower-cased) and the body (`parseReply`).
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

/// `notifCommand`.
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

/// The state back in the order TypeScript keeps it: what was seen before in its order, then the PRs the feed named now.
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

/// What the notification feed says about the open PRs in `old`: none when it cannot say (off, backing off, PRs it cannot match) or
/// when its answer is not a clear one, which TypeScript records (the retry time, an engine error) and this leaves to it.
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

    let watched: BTreeSet<String> = watched_keys(&urls)?.into_iter().collect();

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

/// `withGates`: the rows with each repo's CI gates applied, or a gated row put back to pending when no layer names any.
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
            .then(|| Regex::with_flags(pattern, "i").ok())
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

/// `refreshPrList`: the cache to write, and what to log.
fn refresh(env: &Env, gh: &dyn Gh, now: i64, kind: Kind, force: bool) -> Result<String, Bad> {
    let cfg = config(env)?;
    let meta = env.meta();
    let path = meta.join(format!("prlist-{}.json", kind.name()));
    let old = read_old(&path)?;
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
            && within(now - state.real_at, cfg.reconcile_ms)
            && full_at.is_some_and(|file| now - file < FULL_MAX_AGE_MS);

        if quiet {
            if !kept.write(&notif_path) {
                return Err(Bad::Unsupported);
            }
            return store(env, &cfg, kind, Stored::stand(stamped(old, now, None), now));
        }

        // the server holds caches for the PRs the feed named: dropping them is a call to its socket, which TypeScript makes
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
        let probes = match &login {
            None => vec![read_probe(gh, &search_query(&cfg.orgs))?],
            Some(me) => review_orgs(&cfg.orgs)
                .into_iter()
                .map(|org| read_probe(gh, &review_search(me, org)))
                .collect::<Result<Vec<_>, _>>()?,
        };
        let signature = probes
            .iter()
            .map(|pred| pred.signature.as_str())
            .collect::<Vec<_>>()
            .join("\n--\n");

        if !force
            && !hinted
            && !changed
            && old.get("error").is_none()
            && old.get("signature").and_then(Value::as_str) == Some(signature.as_str())
            && is_young(full_at, now, FULL_MAX_AGE_MS)
        {
            return Ok(stamped(old.clone(), now, login.as_deref()));
        }
        let rows = read_rows(gh, &cfg.orgs, login.as_deref(), &probes, now)?;
        let mut cache = Obj::new();

        cache.insert("at".into(), Value::from(now));
        cache.insert(
            "rows".into(),
            Value::Array(carry_seen_at(rows, &old_rows, &now_iso)),
        );
        cache.insert("signature".into(), Value::String(signature));
        cache.insert("fullAt".into(), Value::from(now));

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

    store(env, &cfg, kind, stored)
}

/// The rows of a full read: the reviews of `login`, else the viewer's own PRs, each in pages sized from its probe.
fn read_rows(
    gh: &dyn Gh,
    orgs: &[String],
    login: Option<&str>,
    probes: &[Probe],
    now: i64,
) -> Result<Vec<Value>, Bad> {
    let cap = if login.is_some() {
        REVIEW_PAGE_SIZE
    } else {
        MAX_PAGE_SIZE
    };
    let sizes: Vec<usize> = probes
        .iter()
        .map(|pred| cap.min(page_size_for(pred.count)))
        .collect();

    match login {
        Some(me) => read_reviews(gh, orgs, &sizes, me),
        None => read_my_prs(
            gh,
            orgs,
            sizes.first().copied().unwrap_or(MAX_PAGE_SIZE),
            now,
        ),
    }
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
fn store(env: &Env, cfg: &Config, kind: Kind, stored: Stored) -> Result<String, Bad> {
    let (now, after) = (stored.now, stored.after);
    let mut cache = stored.cache;
    let meta = env.meta();
    let path = meta.join(format!("prlist-{}.json", kind.name()));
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
    let Ok(mut text) = serde_json::to_string_pretty(&Value::Object(cache)) else {
        return Err(Bad::Unsupported);
    };

    text.push('\n');

    if !write_file(&path, &text, None) {
        return Err(Bad::Unsupported);
    }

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

/// `overbridge prs refresh [--force]` and `reviews refresh [--force]` with the process boundary, the environment and the clock injected through `gh`.
///
/// The line to log comes back with the exit instead of through a callback.
pub fn run_with(env: &Env, gh: &dyn Gh, kind: Kind, args: &[&str]) -> (Exit, Option<String>) {
    let force = match args {
        [] => false,
        ["--force"] => true,
        _ => return (Exit::Fallback, None),
    };

    match refresh(env, gh, gh.now(), kind, force) {
        Ok(line) => (Exit::Code(0), Some(line)),
        Err(_) => (Exit::Fallback, None),
    }
}

/// `overbridge prs refresh` and `reviews refresh`.
pub fn run(env: &Env, kind: Kind, args: &[&str], log: &mut dyn FnMut(&str)) -> Exit {
    let (exit, line) = run_with(env, &CommandGh, kind, args);

    if let Some(line) = line {
        log(&line);
    }

    exit
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn a_cache_is_young_until_an_interval_old_or_an_interval_ahead() {
        assert_eq!(
            [
                is_young(Some(1000), 1500, 600),
                is_young(Some(1000), 1600, 600),
                is_young(Some(2000), 1000, 600),
                is_young(Some(1500), 1000, 600),
                is_young(None, 1000, 600),
            ],
            [true, false, false, true, false]
        );
    }

    #[test]
    fn a_gated_row_is_pending_again_in_place_and_others_are_untouched() {
        let gated = json!({"repo":"a","ci":"success","gated":true,"x":1});
        let bare = json!({"repo":"a","gated":true});
        let plain = json!({"repo":"a","ci":"success","gated":false});

        assert_eq!(
            serde_json::to_string(&ungate(gated)).unwrap(),
            r#"{"repo":"a","ci":"pending","x":1}"#
        );
        assert_eq!(
            serde_json::to_string(&ungate(bare)).unwrap(),
            r#"{"repo":"a","ci":"pending"}"#
        );
        assert_eq!(ungate(plain.clone()), plain);
    }

    #[test]
    fn a_row_keeps_its_first_sighting_and_a_new_one_gets_the_clock() {
        let rows = carry_seen_at(
            vec![json!({"url":"a"}), json!({"url":"b"})],
            &[
                json!({"url":"a","seenAt":"then"}),
                json!({"url":"b","seenAt":""}),
            ],
            "now",
        );

        assert_eq!(
            rows,
            vec![
                json!({"url":"a","seenAt":"then"}),
                json!({"url":"b","seenAt":"now"})
            ]
        );
    }

    #[test]
    fn watched_keys_name_each_github_pull_request_once_in_lower_case() {
        let keys = watched_keys(&[
            "https://github.com/Acme/App/pull/7",
            "https://github.com/Acme/App/pull/7/files",
            "https://example.com/x",
        ])
        .unwrap();

        assert_eq!(keys, HashSet::from(["acme/app#7".to_owned()]));
    }

    #[test]
    fn javascript_prints_floats_and_array_index_keys_differently() {
        assert_eq!(
            [
                plain(&json!({"a": [1, "x", null]})),
                plain(&json!({"a": 1.5})),
                plain(&json!({"7": 1})),
                plain(&json!({"a": 9_007_199_254_740_993_i64})),
            ],
            [true, false, false, false]
        );
    }
}
