//! `overbridge prs refresh` and `reviews refresh`: read the PR lists into `<meta>/prlist-prs.json` and `prlist-reviews.json`.
//!
//! The twin of `refreshPrList` in `src/prlist-refresh.ts`. The cache and the log line are what TypeScript writes, byte for
//! byte. Anything TypeScript derives more from than this reads is left to it before the cache is written: a reply of an
//! unexpected shape, a number JavaScript prints differently, CI gates, an owner layer or webhooks in the root config,
//! `GH_TOKEN` (the reviews list keys its login on the account), a cache file of an odd shape, and the notifications probe
//! (a young cache of a list whose PRs it can name), which costs a `gh` call this does not make.

use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::os::unix::fs::OpenOptionsExt as _;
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
        let code = child.wait().ok().and_then(|s| s.code());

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
fn first_line(r: &Done) -> &str {
    let text = if r.stderr.is_empty() {
        &r.stdout
    } else {
        &r.stderr
    };

    js_trim(text).split('\n').next().unwrap_or("")
}

/// The first line of the output, or `exit <code>` when there is none.
fn failure(r: &Done) -> Result<String, Bad> {
    match first_line(r) {
        "" => Ok(format!("exit {}", r.code.ok_or(Bad::Unsupported)?)),
        line => Ok(line.to_owned()),
    }
}

/// `parseReply` and `readProbe`: the reply's body decides, since `gh api graphql` exits 1 when any node errors yet prints the data.
fn reply<T>(
    r: &Done,
    parse: impl Fn(&str) -> Result<T, Bad>,
    step: Option<&str>,
) -> Result<T, Bad> {
    match parse(&r.stdout) {
        Err(Bad::Error(_)) if !r.ok => Err(Bad::Error(format!(
            "gh api graphql failed: {}{}",
            failure(r)?,
            step.map_or_else(String::new, |s| format!(" ({s})"))
        ))),
        other => other,
    }
}

/// `readProbe`.
fn read_probe(gh: &dyn Gh, q: &str) -> Result<Probe, Bad> {
    reply(&call(gh, &probe_command(q), SYNC_LIMIT)?, parse_probe, None)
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
        let done: Vec<Result<Vec<Value>, Bad>> = std::thread::scope(|s| {
            let mut started = Vec::new();

            for part in wave {
                started.push(s.spawn(move || detail_rows(gh, part)));
            }

            started
                .into_iter()
                .map(|h| h.join().unwrap_or(Err(Bad::Unsupported)))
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
        orgs.iter().map(|o| Some(o.as_str())).collect()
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

    for (i, org) in review_orgs(orgs).into_iter().enumerate() {
        let size = page_sizes.get(i).copied().unwrap_or(REVIEW_PAGE_SIZE);
        let r = call(gh, &review_command(login, org, size), SYNC_LIMIT)?;

        if !r.ok {
            return Err(Bad::Error(format!(
                "gh api graphql failed: {}",
                first_line(&r)
            )));
        }
        lists.push(rows_from_reviews(&r.stdout, login)?);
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

            who.ok.then_some(who.stdout).filter(|s| !s.is_empty())
        })
        .ok()
        .ok_or(Bad::Unsupported)?;

    if unrunnable {
        return Err(Bad::Unsupported);
    }

    match found.filter(|s| !s.is_empty()) {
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
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Whether JavaScript prints the value as `serde_json` does: no float, no integer past a double, no key it lists first.
fn plain(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_i64().is_some_and(|i| i.abs() <= SAFE),
        Value::Array(a) => a.iter().all(plain),
        Value::Object(o) => o.iter().all(|(k, v)| !is_index(k) && plain(v)),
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
        let mut o = Obj::new();

        o.insert("at".into(), Value::from(0));
        o.insert("rows".into(), Value::Array(Vec::new()));

        o
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(empty());
    };
    let text = String::from_utf8(bytes).ok().ok_or(Bad::Unsupported)?;
    let Value::Object(old) = (match crate::prlist_rows::parse_json(&text) {
        Ok(v) => v,
        Err(Bad::Error(_)) => return Ok(empty()),
        Err(Bad::Unsupported) => return Err(Bad::Unsupported),
    }) else {
        return Err(Bad::Unsupported);
    };
    let rows = old.get("rows").and_then(Value::as_array);
    let ints = |k: &str| old.get(k).is_none_or(Value::is_i64);
    let strings = |k: &str| old.get(k).is_none_or(Value::is_string);
    let seen_ok = rows.is_some_and(|rows| {
        rows.iter().all(|r| {
            r.as_object().is_some_and(|r| {
                r.get("seenAt").is_none_or(|s| {
                    !truthy(s) || (s.is_string() && r.get("url").is_some_and(Value::is_string))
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
        .filter_map(|r| {
            let seen = r.get("seenAt").filter(|s| truthy(s))?.as_str()?;

            Some((r.get("url")?.as_str()?.to_owned(), seen.to_owned()))
        })
        .collect()
}

/// `carrySeenAt`: each row with its first sighting, kept from the cached rows for a URL already listed.
fn carry_seen_at(rows: Vec<Value>, previous: &[Value], now: &str) -> Vec<Value> {
    let seen = seen_of(previous);

    rows.into_iter()
        .map(|mut r| {
            let url = r.get("url").and_then(Value::as_str).unwrap_or("");
            let at = seen.get(url).map_or(now, String::as_str).to_owned();

            if let Value::Object(o) = &mut r {
                o.insert("seenAt".into(), Value::String(at));
            }

            r
        })
        .collect()
}

/// `gateRow` with no gate: a gated row is pending again.
fn ungate(row: Value) -> Value {
    let Value::Object(o) = row else {
        return row;
    };

    if !o.get("gated").is_some_and(truthy) {
        return Value::Object(o);
    }
    let mut out: Obj = o.into_iter().filter(|(k, _)| k != "gated").collect();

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

        if let Some(m) = re.find(url)
            && let (Some(slug), Some(number)) = (m.group(1), m.group(2))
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
            Ok(Value::Object(o)) => o,
            Ok(_) | Err(Bad::Error(_)) => return Ok(empty),
            Err(Bad::Unsupported) => return Err(Bad::Unsupported),
        };
        let number = |k: &str, dflt: i64| match raw.get(k) {
            Some(Value::Number(n)) => n
                .as_i64()
                .filter(|i| i.abs() <= SAFE)
                .ok_or(Bad::Unsupported),
            _ => Ok(dflt),
        };
        let text = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
        let seen: Vec<(String, String)> =
            raw.get("seen")
                .and_then(Value::as_object)
                .map_or_else(Vec::new, |o| {
                    o.iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                        .collect()
                });

        if seen.iter().any(|(k, _)| is_index(k)) {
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
        let mut o = Obj::new();

        if let Some(e) = &self.etag {
            o.insert("etag".into(), Value::String(e.clone()));
        }

        if let Some(m) = &self.last_modified {
            o.insert("lastModified".into(), Value::String(m.clone()));
        }
        o.insert("nextAt".into(), Value::from(self.next_at));
        o.insert("retryAt".into(), Value::from(self.retry_at));
        o.insert("realAt".into(), Value::from(self.real_at));
        o.insert(
            "seen".into(),
            Value::Object(
                self.seen
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect(),
            ),
        );
        let Ok(mut text) = serde_json::to_string(&Value::Object(o)) else {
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
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut open = std::fs::OpenOptions::new();

    open.write(true).create(true).truncate(true);

    if let Some(m) = mode {
        open.mode(m);
    }

    std::fs::create_dir_all(dir).is_ok()
        && open
            .open(&tmp)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
            .is_ok()
        && std::fs::rename(&tmp, path).is_ok()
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
        .map(|o| o.as_str().map(str::to_owned).ok_or(Bad::Unsupported))
        .collect::<Result<Vec<_>, _>>()?;
    let layer_list =
        std::iter::once(json.get("defaults")).chain(["owners", "repos"].iter().flat_map(|k| {
            json.get(*k)
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|m| m.values().map(Some))
        }));

    for layer in layer_list.flatten() {
        let gates = layer.get("ci").and_then(|c| c.get("gates"));

        if gates.is_some_and(|g| g.as_array().is_none_or(|a| !a.is_empty())) {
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
        .and_then(|w| w.get("enabled"))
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
        .map_or_else(Vec::new, |a| a.iter().collect());
    let open: Vec<&Value> = rows
        .into_iter()
        .filter(|r| !r.get("merged").is_some_and(truthy))
        .collect();
    let urls: Vec<&str> = open
        .iter()
        .map(|r| r.get("url").and_then(Value::as_str).unwrap_or(""))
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
            .map(|p| p.signature.as_str())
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
            .map(|p| cap.min(page_size_for(p.count)))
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
        .map_or_else(Vec::new, |a| a.iter().cloned().map(ungate).collect());

    cache.insert("rows".into(), Value::Array(rows.clone()));
    let failed = cache.get("error").is_some();
    let message = cache
        .get("error")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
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
        .filter(|r| !r.get("merged").is_some_and(truthy))
        .count();

    Ok(format!(
        "{}: {open} open PR(s){}",
        kind.name(),
        message.map_or_else(String::new, |m| format!("; {m}"))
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
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or_default()
    };

    run_with(
        env,
        &CommandGh,
        &|k| std::env::var(k).ok(),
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
