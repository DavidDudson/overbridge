//! `overbridge prs refresh` and `reviews refresh`: read the PR lists into `<meta>/prlist-prs.json` and `prlist-reviews.json`.
//!
//! The twin of `refreshPrList` in `src/prlist-refresh.ts`. The cache and the log line are what TypeScript writes, byte for
//! byte. Anything TypeScript derives more from than this reads is left to it before the cache is written: a reply of an
//! unexpected shape, a number JavaScript prints differently, CI gates, an owner layer or webhooks in the root config,
//! `GH_TOKEN` (the reviews list keys its login on the account), a cache file of an odd shape, and the notifications probe
//! (a young cache of a list whose PRs it can name), which costs a `gh` call this does not make.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ob_config::load_root_layers;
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
}

/// Runs the command with this process's `PATH`, every call time-limited.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommandGh;

impl Gh for CommandGh {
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
        let code = child.wait().ok().and_then(|string| string.code());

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
            step.map_or_else(String::new, |string| format!(" ({string})"))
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
        let done: Vec<Result<Vec<Value>, Bad>> = std::thread::scope(|string| {
            let mut started = Vec::new();

            for part in wave {
                started.push(string.spawn(move || detail_rows(gh, part)));
            }

            started
                .into_iter()
                .map(|head| head.join().unwrap_or(Err(Bad::Unsupported)))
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
        orgs.iter().map(|obj| Some(obj.as_str())).collect()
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

    for (index, org) in review_orgs(orgs).into_iter().enumerate() {
        let size = page_sizes.get(index).copied().unwrap_or(REVIEW_PAGE_SIZE);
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
fn github_login(
    gh: &dyn Gh,
    values: &Values,
    vars: &dyn Fn(&str) -> Option<String>,
    now: i64,
) -> Result<String, Bad> {
    let stamp = values.account_stamp(vars).ok().ok_or(Bad::Unsupported)?;
    let cmd: Vec<String> = ["gh", "api", "user", "--jq", ".login"]
        .map(str::to_owned)
        .to_vec();
    let mut failed = String::new();
    let mut unrunnable = false;
    let found = values
        .cached(&format!("gh:user:{stamp}"), USER_TTL_MS, now, || {
            let Some(who) = gh.run(&cmd, SYNC_LIMIT) else {
                unrunnable = true;

                return None;
            };

            first_line(&who).clone_into(&mut failed);

            who.ok
                .then_some(who.stdout)
                .filter(|string| !string.is_empty())
        })
        .ok()
        .ok_or(Bad::Unsupported)?;

    if unrunnable {
        return Err(Bad::Unsupported);
    }

    match found.filter(|string| !string.is_empty()) {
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
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(byte) => *byte,
        Value::Number(num) => num.as_f64().is_some_and(|file| file != 0.0),
        Value::String(string) => !string.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Whether JavaScript prints the value as `serde_json` does: no float, no integer past a double, no key it lists first.
fn plain(value: &Value) -> bool {
    match value {
        Value::Number(num) => num.as_i64().is_some_and(|index| index.abs() <= SAFE),
        Value::Array(arg) => arg.iter().all(plain),
        Value::Object(obj) => obj
            .iter()
            .all(|(key, value)| !is_index(key) && plain(value)),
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
        let mut obj = Obj::new();

        obj.insert("at".into(), Value::from(0));
        obj.insert("rows".into(), Value::Array(Vec::new()));

        obj
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(empty());
    };
    let text = String::from_utf8(bytes).ok().ok_or(Bad::Unsupported)?;
    let Value::Object(old) = (match crate::prlist_rows::parse_json(&text) {
        Ok(value) => value,
        Err(Bad::Error(_)) => return Ok(empty()),
        Err(Bad::Unsupported) => return Err(Bad::Unsupported),
    }) else {
        return Err(Bad::Unsupported);
    };
    let rows = old.get("rows").and_then(Value::as_array);
    let ints = |key: &str| old.get(key).is_none_or(Value::is_i64);
    let strings = |key: &str| old.get(key).is_none_or(Value::is_string);
    let seen_ok = rows.is_some_and(|rows| {
        rows.iter().all(|result| {
            result.as_object().is_some_and(|result| {
                result.get("seenAt").is_none_or(|string| {
                    !truthy(string)
                        || (string.is_string() && result.get("url").is_some_and(Value::is_string))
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
                .filter(|string| truthy(string))?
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

            if let Value::Object(obj) = &mut result {
                obj.insert("seenAt".into(), Value::String(at));
            }

            result
        })
        .collect()
}

/// `gateRow` with no gate: a gated row is pending again.
fn ungate(row: Value) -> Value {
    let Value::Object(obj) = row else {
        return row;
    };

    if !obj.get("gated").is_some_and(truthy) {
        return Value::Object(obj);
    }
    let mut out: Obj = obj.into_iter().filter(|(key, _)| key != "gated").collect();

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

        if let Some(module) = re.find(url)
            && let (Some(slug), Some(number)) = (module.group(1), module.group(2))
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
            Ok(Value::Object(obj)) => obj,
            Ok(_) | Err(Bad::Error(_)) => return Ok(empty),
            Err(Bad::Unsupported) => return Err(Bad::Unsupported),
        };
        let number = |key: &str, dflt: i64| match raw.get(key) {
            Some(Value::Number(num)) => num
                .as_i64()
                .filter(|index| index.abs() <= SAFE)
                .ok_or(Bad::Unsupported),
            _ => Ok(dflt),
        };
        let text = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_owned);
        let seen: Vec<(String, String)> =
            raw.get("seen")
                .and_then(Value::as_object)
                .map_or_else(Vec::new, |obj| {
                    obj.iter()
                        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                        .collect()
                });

        if seen.iter().any(|(key, _)| is_index(key)) {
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
        let mut obj = Obj::new();

        if let Some(err) = &self.etag {
            obj.insert("etag".into(), Value::String(err.clone()));
        }

        if let Some(module) = &self.last_modified {
            obj.insert("lastModified".into(), Value::String(module.clone()));
        }
        obj.insert("nextAt".into(), Value::from(self.next_at));
        obj.insert("retryAt".into(), Value::from(self.retry_at));
        obj.insert("realAt".into(), Value::from(self.real_at));
        obj.insert(
            "seen".into(),
            Value::Object(
                self.seen
                    .iter()
                    .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                    .collect(),
            ),
        );
        let Ok(mut text) = serde_json::to_string(&Value::Object(obj)) else {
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
            Some(module) => ob_fs::write_atomic_mode(path, text.as_bytes(), module),
            None => ob_fs::write_atomic(path, text.as_bytes()),
        }
        .is_ok()
}

/// What the root config says that a refresh reads.
struct Config {
    orgs: Vec<String>,
    conditional_poll: bool,
}

/// The root config, or [`Bad::Unsupported`] for what this does not judge: CI gates, webhooks (they leave hints to take).
fn config(env: &Env, kind: Kind) -> Result<Config, Bad> {
    let layers = load_root_layers(&env.root.join("config.yml"))
        .ok()
        .ok_or(Bad::Unsupported)?;
    let json = layers.to_json();
    let orgs = json
        .get("githubOrgs")
        .and_then(Value::as_array)
        .ok_or(Bad::Unsupported)?
        .iter()
        .map(|obj| obj.as_str().map(str::to_owned).ok_or(Bad::Unsupported))
        .collect::<Result<Vec<_>, _>>()?;
    let layer_list =
        std::iter::once(json.get("defaults")).chain(["owners", "repos"].iter().flat_map(|key| {
            json.get(*key)
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|module| module.values().map(Some))
        }));

    for layer in layer_list.flatten() {
        let gates = layer.get("ci").and_then(|ch| ch.get("gates"));

        if gates.is_some_and(|guard| guard.as_array().is_none_or(|arg| !arg.is_empty())) {
            return Err(Bad::Unsupported);
        }
    }
    let watch = json.get("watch").ok_or(Bad::Unsupported)?;
    let conditional_poll = watch
        .get("conditionalPoll")
        .and_then(Value::as_bool)
        .ok_or(Bad::Unsupported)?;
    let webhooks = watch
        .get("webhooks")
        .and_then(|work| work.get("enabled"))
        .and_then(Value::as_bool)
        .ok_or(Bad::Unsupported)?;

    if kind == Kind::Prs && webhooks {
        return Err(Bad::Unsupported);
    }

    Ok(Config {
        orgs,
        conditional_poll,
    })
}

/// Whether the notifications probe could answer for this refresh: it then costs a call this does not make.
fn notif_possible(old: &Obj, cfg: &Config, state: &Notif, now: i64) -> Result<bool, Bad> {
    let rows: Vec<&Value> = old
        .get("rows")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |arg| arg.iter().collect());
    let open: Vec<&Value> = rows
        .into_iter()
        .filter(|result| !result.get("merged").is_some_and(truthy))
        .collect();
    let urls: Vec<&str> = open
        .iter()
        .map(|result| result.get("url").and_then(Value::as_str).unwrap_or(""))
        .collect();

    if !cfg.conditional_poll || open.is_empty() || now < state.retry_at {
        return Ok(false);
    }

    Ok(watched_keys(&urls)?.len() >= open.len())
}

/// `refreshPrList`: the cache to write, and what to log.
fn refresh(
    env: &Env,
    gh: &dyn Gh,
    vars: &dyn Fn(&str) -> Option<String>,
    now: i64,
    kind: Kind,
    force: bool,
) -> Result<String, Bad> {
    let cfg = config(env, kind)?;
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

    if kind == Kind::Prs
        && !force
        && old.get("error").is_none()
        && full_at.is_some()
        && notif_possible(&old, &cfg, &state, now)?
    {
        return Err(Bad::Unsupported);
    }

    let read = || -> Result<Obj, Bad> {
        let login = match kind {
            Kind::Reviews => Some(github_login(gh, &values, vars, now)?),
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
            .map(|pair| pair.signature.as_str())
            .collect::<Vec<_>>()
            .join("\n--\n");

        if !force
            && old.get("error").is_none()
            && old.get("signature").and_then(Value::as_str) == Some(signature.as_str())
            && is_young(full_at, now, FULL_MAX_AGE_MS)
        {
            let mut kept = old.clone();

            kept.insert("at".into(), Value::from(now));

            if let Some(me) = &login {
                kept.insert("login".into(), Value::String(me.clone()));
            }

            return Ok(kept);
        }
        let cap = if kind == Kind::Reviews {
            REVIEW_PAGE_SIZE
        } else {
            MAX_PAGE_SIZE
        };
        let sizes: Vec<usize> = probes
            .iter()
            .map(|pair| cap.min(page_size_for(pair.count)))
            .collect();
        let rows = match &login {
            Some(me) => read_reviews(gh, &cfg.orgs, &sizes, me)?,
            None => read_my_prs(
                gh,
                &cfg.orgs,
                sizes.first().copied().unwrap_or(MAX_PAGE_SIZE),
                now,
            )?,
        };
        let mut cache = Obj::new();

        cache.insert("at".into(), Value::from(now));
        cache.insert(
            "rows".into(),
            Value::Array(carry_seen_at(rows, &old_rows, &now_iso)),
        );
        cache.insert("signature".into(), Value::String(signature));
        cache.insert("fullAt".into(), Value::from(now));

        if let Some(me) = &login {
            cache.insert("login".into(), Value::String(me.clone()));
        }

        Ok(cache)
    };
    let cache = match read() {
        Ok(cache) => cache,
        Err(Bad::Unsupported) => return Err(Bad::Unsupported),
        Err(Bad::Error(message)) => {
            let mut failed = old.clone();

            failed.insert("at".into(), Value::from(now));
            failed.insert("error".into(), Value::String(message));

            failed
        }
    };

    store(env, kind, cache, now)
}

/// Write the cache, then the notification state, and say what to log.
fn store(env: &Env, kind: Kind, mut cache: Obj, now: i64) -> Result<String, Bad> {
    let meta = env.meta();
    let path = meta.join(format!("prlist-{}.json", kind.name()));
    let notif_path = meta.join("notif-probe.json");
    let rows: Vec<Value> = cache
        .get("rows")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |arg| arg.iter().cloned().map(ungate).collect());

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
    if kind == Kind::Prs && !failed {
        let mut next = Notif::read(&notif_path)?;

        next.real_at = now;

        if !next.write(&notif_path) {
            return Err(Bad::Unsupported);
        }
        std::fs::remove_file(meta.join("watch-hints.jsonl.taken")).unwrap_or_default();
    }
    let open = rows
        .iter()
        .filter(|result| !result.get("merged").is_some_and(truthy))
        .count();

    Ok(format!(
        "{}: {open} open PR(s){}",
        kind.name(),
        message.map_or_else(String::new, |module| format!("; {module}"))
    ))
}

/// `overbridge prs refresh [--force]` and `reviews refresh [--force]` with the process boundary, the environment and the clock injected.
#[expect(
    clippy::too_many_arguments,
    reason = "the process boundary, environment and clock are injected one by one"
)]
pub fn run_with(
    env: &Env,
    gh: &dyn Gh,
    vars: &dyn Fn(&str) -> Option<String>,
    now: &dyn Fn() -> i64,
    kind: Kind,
    args: &[&str],
    log: &mut dyn FnMut(&str),
) -> Exit {
    let force = match args {
        [] => false,
        ["--force"] => true,
        _ => return Exit::Fallback,
    };

    match refresh(env, gh, vars, now(), kind, force) {
        Ok(line) => {
            log(&line);

            Exit::Code(0)
        }
        Err(_) => Exit::Fallback,
    }
}

/// `overbridge prs refresh` and `reviews refresh`.
pub fn run(env: &Env, kind: Kind, args: &[&str], log: &mut dyn FnMut(&str)) -> Exit {
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|data| i64::try_from(data.as_millis()).ok())
            .unwrap_or_default()
    };

    run_with(
        env,
        &CommandGh,
        &|key| std::env::var(key).ok(),
        &now,
        kind,
        args,
        log,
    )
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
