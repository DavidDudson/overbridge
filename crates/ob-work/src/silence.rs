//! `overbridge silence [ls|refresh|toggle <url>]`: silenced list items.
//!
//! `silenced.json` holds what the user chose; only `toggle` writes it. `mentions.json` holds the newest comment that
//! mentions the user on each watched item; only `refresh` writes it. A mention newer than a silence lifts it.
//! The panes read both files and start `silence refresh` in the background.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_cli::Env;
use ob_gh::{
    ClientConfig, GhClient, NotifSource as _, RateGate, is_github_item, parse_utc, scan_mentions,
    system_clock,
};
use serde_json::{Map, Value, json};

use crate::{Exit, Io, Server};

const USAGE: &str = "usage: overbridge silence [ls|refresh|toggle <url>]";

/// A scan of an unchanged set still runs this often: an item a tab lists with no update time changes unseen.
const MAX_AGE_MS: u64 = 10 * 60_000;

/// What silence reads from a row of any tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    url: String,
    team: bool,
    seen_at: Option<String>,
    updated_at: Option<String>,
}

/// url to (state, at), in the order the file lists them; a re-set keeps its place, so the file diff stays stable.
#[derive(Debug, Clone, Default)]
struct Store(Vec<(String, (String, String))>);

impl Store {
    fn get(&self, url: &str) -> Option<&(String, String)> {
        self.0.iter().find(|(u, _)| u == url).map(|(_, e)| e)
    }

    fn insert(&mut self, url: String, entry: (String, String)) {
        match self.0.iter_mut().find(|(u, _)| *u == url) {
            Some((_, e)) => *e = entry,
            None => self.0.push((url, entry)),
        }
    }

    fn iter(&self) -> impl Iterator<Item = &(String, (String, String))> {
        self.0.iter()
    }
}

/// The cached rows of one list, and when it was last read (0 for never).
struct List {
    at: u64,
    rows: Vec<Row>,
}

fn read_value(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_owned)
}

fn row_of(v: &Value) -> Option<Row> {
    Some(Row {
        url: text(v, "url")?,
        team: v.get("group").and_then(Value::as_str) == Some("team"),
        seen_at: text(v, "seenAt"),
        updated_at: text(v, "updatedAt"),
    })
}

/// A work row the TypeScript reader accepts: every field it checks has its type.
fn is_work_row(v: &Value) -> bool {
    let strings = |k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().all(Value::is_string))
    };
    let string = |k: &str| v.get(k).is_some_and(Value::is_string);
    let opt_string = |k: &str| v.get(k).is_none_or(Value::is_string);

    ["repo", "id", "title", "url", "updatedAt"]
        .iter()
        .all(|k| string(k))
        && matches!(
            v.get("status").and_then(Value::as_str),
            Some("todo" | "in-progress" | "blocked" | "done")
        )
        && strings("blockedBy")
        && strings("labels")
        && (v.get("repos").is_none() || strings("repos"))
        && ["parent", "epic", "epicTitle", "type"]
            .iter()
            .all(|k| opt_string(k))
        && v.get("priority").is_none_or(Value::is_number)
}

fn pr_list(meta: &Path, kind: &str) -> List {
    let cache = read_value(&meta.join(format!("prlist-{kind}.json")));
    let at = cache
        .as_ref()
        .and_then(|c| c.get("at")?.as_u64())
        .unwrap_or(0);
    let rows = cache
        .as_ref()
        .and_then(|c| c.get("rows")?.as_array())
        .map_or_else(Default::default, |rows| {
            rows.iter()
                .filter(|r| {
                    kind == "reviews" || r.get("merged").and_then(Value::as_bool) != Some(true)
                })
                .filter_map(row_of)
                .collect()
        });

    List { at, rows }
}

fn worklist(meta: &Path) -> List {
    let cache = read_value(&meta.join("worklist.json"));
    let valid = cache.as_ref().filter(|c| {
        c.get("rows").is_some_and(Value::is_array) && c.get("notes").is_some_and(Value::is_array)
    });
    let at = valid.and_then(|c| c.get("at")?.as_u64()).unwrap_or(0);
    let rows =
        valid
            .and_then(|c| c.get("rows")?.as_array())
            .map_or_else(Default::default, |rows| {
                rows.iter()
                    .filter(|r| is_work_row(r))
                    .filter_map(row_of)
                    .collect()
            });

    List { at, rows }
}

/// The three lists: my PRs (merged ones left out), reviews, work items.
fn lists(meta: &Path) -> [List; 3] {
    [
        pr_list(meta, "prs"),
        pr_list(meta, "reviews"),
        worklist(meta),
    ]
}

fn listed_rows(meta: &Path) -> Vec<Row> {
    lists(meta).into_iter().flat_map(|l| l.rows).collect()
}

/// The URLs every tab lists, or none while any list was never read.
fn listed_urls(meta: &Path) -> Option<BTreeSet<String>> {
    let lists = lists(meta);

    if lists.iter().any(|l| l.at == 0) {
        return None;
    }

    Some(
        lists
            .into_iter()
            .flat_map(|l| l.rows)
            .map(|r| r.url)
            .collect(),
    )
}

fn parse_store(raw: &Value) -> Store {
    Store(
        raw.get("items")
            .and_then(Value::as_object)
            .map_or_else(Default::default, |items| {
                items
                    .iter()
                    .filter_map(|(url, e)| {
                        let state =
                            text(e, "state").filter(|s| s == "silenced" || s == "unsilenced")?;

                        Some((url.clone(), (state, text(e, "at")?)))
                    })
                    .collect()
            }),
    )
}

fn read_store(meta: &Path) -> Store {
    read_value(&meta.join("silenced.json")).map_or_else(Store::default, |v| parse_store(&v))
}

/// Why a silence could not be read, written or scanned for, worded for the user.
#[derive(Debug)]
struct SilenceError(String);

impl std::fmt::Display for SilenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SilenceError {}

impl From<String> for SilenceError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for SilenceError {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<ob_fs::FsError> for SilenceError {
    fn from(e: ob_fs::FsError) -> Self {
        Self(e.to_string())
    }
}

impl From<std::io::Error> for SilenceError {
    fn from(e: std::io::Error) -> Self {
        Self(e.to_string())
    }
}

/// The store for a toggle to write back: a missing file is empty; one it cannot read is an error, so a write never
/// replaces silences it could not read.
fn read_store_for_write(path: &Path) -> Result<Store, SilenceError> {
    let body = match std::fs::read_to_string(path) {
        Ok(body) => body,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(e) => return Err(e.into()),
    };
    let shown = path.display();
    let raw: Value = serde_json::from_str(&body).ok().ok_or_else(|| {
        format!("{shown} is not valid JSON; fix or delete it to silence items again")
    })?;

    if !raw.get("items").is_some_and(Value::is_object) {
        return Err(SilenceError(format!(
            "{shown} has no \"items\" mapping; fix or delete it to silence items again"
        )));
    }

    Ok(parse_store(&raw))
}

#[derive(Default)]
struct Mentions {
    at: u64,
    by_url: BTreeMap<String, String>,
    error: Option<String>,
    signature: Option<String>,
}

fn read_mentions(meta: &Path) -> Mentions {
    let Some(raw) = read_value(&meta.join("mentions.json")) else {
        return Mentions::default();
    };

    Mentions {
        at: raw.get("at").and_then(Value::as_u64).unwrap_or(0),
        by_url: raw
            .get("mentions")
            .and_then(Value::as_object)
            .map_or_else(Default::default, |m| {
                m.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            }),
        error: text(&raw, "error"),
        signature: text(&raw, "signature"),
    }
}

fn write_mentions(meta: &Path, cache: &Mentions) -> Result<(), SilenceError> {
    let mentions: Map<String, Value> = cache
        .by_url
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    let mut body = Map::new();

    body.insert("at".into(), json!(cache.at));
    body.insert("mentions".into(), Value::Object(mentions));

    if let Some(e) = &cache.error {
        body.insert("error".into(), json!(e));
    }

    if let Some(s) = &cache.signature {
        body.insert("signature".into(), json!(s));
    }
    std::fs::create_dir_all(meta)?;
    ob_fs::write_json(&meta.join("mentions.json"), &Value::Object(body))?;

    Ok(())
}

/// When an item's silence started.
enum Since {
    /// A team review with no first sighting: any mention lifts it.
    Always,
    /// A time that does not parse: no comparison holds, so the silence stays.
    Unreadable,
    At(u64),
}

/// When the item's silence started: the toggle, or for a team review its first sighting. None when not silenced.
fn silenced_since(row: &Row, store: &Store) -> Option<Since> {
    let at = |t: &str| parse_utc(t).map_or(Since::Unreadable, Since::At);

    if let Some((state, when)) = store.get(&row.url) {
        return (state == "silenced").then(|| at(when));
    }

    if !row.team {
        return None;
    }

    Some(row.seen_at.as_deref().map_or(Since::Always, at))
}

fn is_silenced(row: &Row, store: &Store, mentions: &BTreeMap<String, String>) -> bool {
    let Some(since) = silenced_since(row, store) else {
        return false;
    };
    let mentioned = mentions.get(&row.url).and_then(|m| parse_utc(m));

    // a mention that does not parse keeps the silence, as an unreadable start does
    !match (since, mentioned) {
        (Since::Always, Some(_)) => true,
        (Since::At(since), Some(mentioned)) => mentioned > since,
        _ => false,
    }
}

/// The URLs whose mentions are worth reading: every silenced entry and every team review, GitHub only, sorted.
fn watched_urls(rows: &[Row], store: &Store) -> Vec<String> {
    let mut urls: BTreeSet<String> = store
        .iter()
        .filter(|(_, (state, _))| state == "silenced")
        .map(|(url, _)| url.clone())
        .collect();

    for r in rows.iter().filter(|r| r.team) {
        if store.get(&r.url).map(|(s, _)| s.as_str()) != Some("unsilenced") {
            urls.insert(r.url.clone());
        }
    }

    urls.into_iter().filter(|u| is_github_item(u)).collect()
}

fn signature(urls: &[String], rows: &[Row]) -> String {
    let updated: BTreeMap<&str, &str> = rows
        .iter()
        .map(|r| (r.url.as_str(), r.updated_at.as_deref().unwrap_or("")))
        .collect();

    urls.iter()
        .map(|u| format!("{u} {}", updated.get(u.as_str()).copied().unwrap_or("")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a scan at `at` is within `MAX_AGE_MS` of `now`; a stamp further ahead than that is not trusted.
fn is_young(at: u64, now: u64) -> bool {
    if at <= now {
        now - at < MAX_AGE_MS
    } else {
        at - now <= MAX_AGE_MS
    }
}

/// The newest mention per watched URL, from this scan or the last; URLs no longer watched are dropped.
fn keep_newest(
    previous: &BTreeMap<String, String>,
    found: &BTreeMap<String, String>,
    urls: &[String],
) -> BTreeMap<String, String> {
    let when = |t: &String| parse_utc(t).unwrap_or(0);

    urls.iter()
        .filter_map(|u| {
            let newest = [previous.get(u), found.get(u)]
                .into_iter()
                .flatten()
                .reduce(|a, b| if when(b) > when(a) { b } else { a })?;

            Some((u.clone(), newest.clone()))
        })
        .collect()
}

/// `silence ls`: one `url<TAB>since` line per silenced row, or `nothing silenced`.
fn ls(env: &Env, io: &mut Io<'_>) -> Exit {
    let meta = env.meta();
    let store = read_store(&meta);
    let mentions = read_mentions(&meta).by_url;
    let lines: Vec<String> = listed_rows(&meta)
        .iter()
        .filter(|r| is_silenced(r, &store, &mentions))
        .map(|r| {
            format!(
                "{}\t{}",
                r.url,
                store
                    .get(&r.url)
                    .map_or("team review", |(_, at)| at.as_str())
            )
        })
        .collect();
    let out = if lines.is_empty() {
        "nothing silenced".to_owned()
    } else {
        lines.join("\n")
    };

    finish(&writeln!(io.out, "{out}"))
}

/// `silence toggle <url>`: flip one item and say which way it went (on stderr: stdout carries only `ls`).
fn toggle(env: &Env, url: &str, io: &mut Io<'_>) -> Exit {
    let meta = env.meta();
    let row = listed_rows(&meta)
        .into_iter()
        .find(|r| r.url == url)
        .unwrap_or_else(|| Row {
            url: url.to_owned(),
            ..Row::default()
        });

    match toggle_store(&meta, &row, io.now_ms) {
        Ok(state) => finish(&writeln!(io.err, "{state} {url}")),
        Err(e) => fail(io, &format!("could not save the silence for {url}: {e}")),
    }
}

fn toggle_store(meta: &Path, row: &Row, now_ms: u64) -> Result<&'static str, SilenceError> {
    let path = meta.join("silenced.json");
    let store = read_store_for_write(&path)?;
    let mentions = read_mentions(meta).by_url;
    let now = i64::try_from(now_ms)
        .ok()
        .and_then(ob_cli::prlist_rows::iso)
        .ok_or("the clock is out of range")?;
    // with no list to compare against, keep every entry rather than drop what an unread list holds
    let mut next: Store = match listed_urls(meta) {
        Some(urls) => Store(
            store
                .iter()
                .filter(|(u, _)| urls.contains(u))
                .cloned()
                .collect(),
        ),
        None => store.clone(),
    };
    let state = if is_silenced(row, &store, &mentions) {
        "unsilenced"
    } else {
        "silenced"
    };

    next.insert(row.url.clone(), (state.to_owned(), now));
    let items: Map<String, Value> = next
        .iter()
        .map(|(u, (s, at))| (u.clone(), json!({ "state": s, "at": at })))
        .collect();

    std::fs::create_dir_all(meta)?;
    ob_fs::write_json(&path, &json!({ "items": items }))?;

    Ok(state)
}

/// The scan the server answers, or why it failed; none when the server could not take it.
fn served_scan(
    server: &dyn Server,
    urls: &[String],
) -> Option<Result<BTreeMap<String, String>, SilenceError>> {
    let body = json!({ "urls": urls, "force": false }).to_string();
    let (status, reply) = server.post("/refresh/silence", &body)?;
    let reply: Value = serde_json::from_str(&reply).ok()?;

    match status {
        200 => {
            let found = reply.get("mentions")?.as_object()?;

            Some(Ok(found
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()))
        }
        // only the route's own failure carries `scanned: false`; the daemon proxy's 502 means no scan ran
        502 if reply.get("scanned").and_then(Value::as_bool) == Some(false) => {
            Some(Err(SilenceError(text(&reply, "error").unwrap_or_else(
                || "the server could not scan for mentions".to_owned(),
            ))))
        }
        _ => None,
    }
}

/// The longest a scan may run before it is abandoned and recorded as failed.
const SCAN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// The scan with this process's own GitHub client, for a server that cannot take it.
fn local_scan(urls: &[String]) -> Result<BTreeMap<String, String>, SilenceError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let user_failed = |e: &dyn std::fmt::Display| SilenceError(format!("gh api user failed: {e}"));

    runtime
        .block_on(tokio::time::timeout(SCAN_TIMEOUT, async {
            let gate = std::sync::Arc::new(RateGate::new(system_clock()));
            let gh = GhClient::connect(ClientConfig::default(), gate)
                .await
                .map_err(|e| user_failed(&e))?;
            let reply = gh.get("/user", &[]).await.map_err(|e| user_failed(&e))?;
            let me = serde_json::from_str::<Value>(&reply.body)
                .ok()
                .and_then(|v| text(&v, "login"))
                .filter(|l| reply.status == 200 && !l.is_empty())
                .ok_or_else(|| user_failed(&format!("HTTP {}", reply.status)))?;

            scan_mentions(&gh, urls, &me).await.map_err(SilenceError)
        }))
        .ok()
        .ok_or_else(|| {
            SilenceError(format!(
                "the mention scan took longer than {} s",
                SCAN_TIMEOUT.as_secs()
            ))
        })?
}

/// `silence refresh`: scan every watched URL for a mention and write `mentions.json`. Skipped, keeping the last scan,
/// while no watched item changed and that scan is young and good. A failed scan keeps the last mentions and records why.
fn refresh(env: &Env, server: &dyn Server, io: &mut Io<'_>) -> Exit {
    let meta = env.meta();
    let now = io.now_ms;
    let rows = listed_rows(&meta);
    let urls = watched_urls(&rows, &read_store(&meta));
    let sig = signature(&urls, &rows);
    let old = read_mentions(&meta);
    // an item no tab lists has no update time to watch, so its set is scanned every time
    let unseen = urls.iter().any(|u| {
        !rows
            .iter()
            .any(|r| &r.url == u && r.updated_at.as_deref().is_some_and(|t| !t.is_empty()))
    });
    let kept = !unseen
        && old.error.is_none()
        && old.signature.as_deref() == Some(sig.as_str())
        && is_young(old.at, now);
    let cache = if kept {
        old
    } else {
        let found = if urls.is_empty() {
            Ok(BTreeMap::new())
        } else {
            served_scan(server, &urls).unwrap_or_else(|| local_scan(&urls))
        };
        let cache = match found {
            Ok(found) => Mentions {
                at: now,
                by_url: keep_newest(&old.by_url, &found, &urls),
                error: None,
                signature: Some(sig),
            },
            Err(error) => Mentions {
                at: now,
                by_url: old.by_url,
                error: Some(error.to_string()),
                signature: None,
            },
        };

        if let Err(e) = write_mentions(&meta, &cache) {
            return fail(io, &e.to_string());
        }
        cache
    };
    let why = cache
        .error
        .as_deref()
        .map_or(String::new(), |e| format!("; {e}"));

    finish(&writeln!(
        io.err,
        "silence: {} mentioned item(s){why}",
        cache.by_url.len()
    ))
}

fn finish(written: &std::io::Result<()>) -> Exit {
    Exit::Code(i32::from(written.is_err()))
}

fn fail(io: &mut Io<'_>, message: &str) -> Exit {
    // a closed stderr cannot be reported anywhere
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// Run `silence <args>`.
pub(crate) fn run(env: &Env, server: &dyn Server, args: &[&str], io: &mut Io<'_>) -> Exit {
    match args {
        [] | ["ls"] => ls(env, io),
        ["refresh"] => refresh(env, server, io),
        ["toggle", url] => toggle(env, url, io),
        _ => fail(io, USAGE),
    }
}
