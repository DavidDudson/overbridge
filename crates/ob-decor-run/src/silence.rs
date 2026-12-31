//! `overbridge silence [ls|refresh|toggle <url>]`: silenced list items.
//!
//! `silenced.json` holds the user's choices; only `toggle` writes it. `mentions.json` holds the newest comment mentioning the user on each watched
//! item; only `refresh` writes it. A mention newer than a silence lifts it. The sidebar and PR lists read both; obd
//! starts `silence refresh` in the background when it refreshes the @prs list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_env::Env;
use ob_fs::{LockPolicy, StateLock, SystemPace};
use ob_gh::{
    ClientConfig, GhClient, NotifSource as _, RateGate, is_github_item, scan_mentions, system_clock,
};
use ob_prlist::Lists;
use ob_refresh::gh_facts;
use ob_refresh::worklist_values::Values;
use ob_time::parse_utc;
use serde_json::{Map, Value, json};

use crate::{Exit, Io, Server, held_lists, held_worklist};

const USAGE: &str = "usage: overbridge silence [ls|refresh|toggle <url> [--on]]";

/// A scan of an unchanged set still runs this often: an item a tab lists with no update time changes unseen.
const MAX_AGE_MS: u64 = 10 * 60_000;

/// What silence reads from a row of any tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    url: String,
    team: bool,
    seen_at: Option<String>,
    updated_at: Option<String>,
}

/// url to (state, at), in the order the file lists them; a re-set keeps its place, so the file diff stays stable.
#[derive(Debug, Clone, Default)]
pub struct Store(Vec<(String, (String, String))>);

impl Store {
    fn get(&self, url: &str) -> Option<&(String, String)> {
        self.0
            .iter()
            .find(|(unit, _)| unit == url)
            .map(|(_, event)| event)
    }

    fn insert(&mut self, url: String, entry: (String, String)) {
        match self.0.iter_mut().find(|(unit, _)| *unit == url) {
            Some((_, event)) => *event = entry,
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

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

#[must_use]
pub fn row_of(value: &Value) -> Option<Row> {
    Some(Row {
        url: text(value, "url")?,
        team: value.get("group").and_then(Value::as_str) == Some("team"),
        seen_at: text(value, "seenAt"),
        updated_at: text(value, "updatedAt"),
    })
}

/// A work row whose every checked field has its type.
fn is_work_row(value: &Value) -> bool {
    let strings = |key_k: &str| {
        value
            .get(key_k)
            .and_then(Value::as_array)
            .is_some_and(|arg| arg.iter().all(Value::is_string))
    };
    let string = |key_k: &str| value.get(key_k).is_some_and(Value::is_string);
    let opt_string = |key_k: &str| value.get(key_k).is_none_or(Value::is_string);

    ["repo", "id", "title", "url", "updatedAt"]
        .iter()
        .all(|key_k| string(key_k))
        && matches!(
            value.get("status").and_then(Value::as_str),
            Some("todo" | "in-progress" | "blocked" | "done")
        )
        && strings("blockedBy")
        && strings("labels")
        && (value.get("repos").is_none() || strings("repos"))
        && ["parent", "epic", "epicTitle", "type"]
            .iter()
            .all(|key_k| opt_string(key_k))
        && value.get("priority").is_none_or(Value::is_number)
}

fn pr_list(cache: Option<&Value>, kind: &str) -> List {
    let at = cache.and_then(|ch| ch.get("at")?.as_u64()).unwrap_or(0);
    let rows =
        cache
            .and_then(|ch| ch.get("rows")?.as_array())
            .map_or_else(Default::default, |rows| {
                rows.iter()
                    .filter(|result| {
                        kind == "reviews"
                            || result.get("merged").and_then(Value::as_bool) != Some(true)
                    })
                    .filter_map(row_of)
                    .collect()
            });

    List { at, rows }
}

fn worklist(cache: Option<&Value>) -> List {
    let valid = cache.filter(|ch| {
        ch.get("rows").is_some_and(Value::is_array) && ch.get("notes").is_some_and(Value::is_array)
    });
    let at = valid.and_then(|ch| ch.get("at")?.as_u64()).unwrap_or(0);
    let rows =
        valid
            .and_then(|ch| ch.get("rows")?.as_array())
            .map_or_else(Default::default, |rows| {
                rows.iter()
                    .filter(|result| is_work_row(result))
                    .filter_map(row_of)
                    .collect()
            });

    List { at, rows }
}

/// The three lists: my PRs (merged ones left out), reviews, work items.
fn lists(prs: &Lists, held: Option<&Value>) -> [List; 3] {
    [
        pr_list(prs.get("prs"), "prs"),
        pr_list(prs.get("reviews"), "reviews"),
        worklist(held),
    ]
}

fn listed_rows(prs: &Lists, held: Option<&Value>) -> Vec<Row> {
    lists(prs, held)
        .into_iter()
        .flat_map(|line| line.rows)
        .collect()
}

fn partial(held: Option<&Value>) -> bool {
    held.and_then(|list| list.get("partial")?.as_bool()) == Some(true)
}

fn unknown(held: Option<&Value>) -> bool {
    held.is_none() || partial(held)
}

/// The URLs every tab lists, or none while any list was never read.
fn listed_urls(prs: &Lists, held: Option<&Value>) -> Option<BTreeSet<String>> {
    let lists = lists(prs, held);

    if partial(held) || lists.iter().any(|line| line.at == 0) {
        return None;
    }

    // tickets only a scoped work list holds: listed, so their silences are kept
    let elsewhere = held
        .and_then(|list| list.get("listedElsewhere")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|url| url.as_str().map(str::to_owned));

    Some(
        lists
            .into_iter()
            .flat_map(|line| line.rows)
            .map(|result| result.url)
            .chain(elsewhere)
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
                    .filter_map(|(url, event)| {
                        let state = text(event, "state")
                            .filter(|name| name == "silenced" || name == "unsilenced")?;

                        Some((url.clone(), (state, text(event, "at")?)))
                    })
                    .collect()
            }),
    )
}

#[must_use]
pub fn read_store(meta: &Path) -> Store {
    read_value(&meta.join("silenced.json")).map_or_else(Store::default, |value| parse_store(&value))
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
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for SilenceError {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl From<ob_fs::FsError> for SilenceError {
    fn from(err: ob_fs::FsError) -> Self {
        Self(err.to_string())
    }
}

impl From<std::io::Error> for SilenceError {
    fn from(err: std::io::Error) -> Self {
        Self(err.to_string())
    }
}

/// A missing file is empty; an unreadable one is an error, so a toggle never replaces silences it could not read.
fn read_store_for_write(path: &Path) -> Result<Store, SilenceError> {
    let body = match std::fs::read_to_string(path) {
        Ok(body) => body,
        Err(event) if event.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(event) => return Err(event.into()),
    };
    let shown = path.display();
    let raw: Value = serde_json::from_str(&body).ok().ok_or_else(|| {
        format!("{shown} is not valid JSON. To silence items again, fix or delete it")
    })?;

    if !raw.get("items").is_some_and(Value::is_object) {
        return Err(SilenceError(format!(
            "{shown} has no \"items\" mapping. To silence items again, fix or delete it"
        )));
    }

    Ok(parse_store(&raw))
}

#[expect(clippy::partial_pub_fields, reason = "`by_url` is all a caller reads")]
#[derive(Debug, Default)]
pub struct Mentions {
    at: u64,
    pub by_url: BTreeMap<String, String>,
    error: Option<String>,
    signature: Option<String>,
}

#[must_use]
pub fn read_mentions(meta: &Path) -> Mentions {
    let Some(raw) = read_value(&meta.join("mentions.json")) else {
        return Mentions::default();
    };

    Mentions {
        at: raw.get("at").and_then(Value::as_u64).unwrap_or(0),
        by_url: raw.get("mentions").and_then(Value::as_object).map_or_else(
            Default::default,
            |msg| {
                msg.iter()
                    .filter_map(|(key_k, value)| Some((key_k.clone(), value.as_str()?.to_owned())))
                    .collect()
            },
        ),
        error: text(&raw, "error"),
        signature: text(&raw, "signature"),
    }
}

fn write_mentions(meta: &Path, cache: &Mentions) -> Result<(), SilenceError> {
    let mentions: Map<String, Value> = cache
        .by_url
        .iter()
        .map(|(key_k, value)| (key_k.clone(), json!(value)))
        .collect();
    let mut body = Map::new();

    body.insert("at".into(), json!(cache.at));
    body.insert("mentions".into(), Value::Object(mentions));

    if let Some(event) = &cache.error {
        body.insert("error".into(), json!(event));
    }

    if let Some(name) = &cache.signature {
        body.insert("signature".into(), json!(name));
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
    let at = |ticket: &str| parse_utc(ticket).map_or(Since::Unreadable, Since::At);

    if let Some((state, when)) = store.get(&row.url) {
        return (state == "silenced").then(|| at(when));
    }

    if !row.team {
        return None;
    }

    Some(row.seen_at.as_deref().map_or(Since::Always, at))
}

#[must_use]
pub fn is_silenced(row: &Row, store: &Store, mentions: &BTreeMap<String, String>) -> bool {
    let Some(since) = silenced_since(row, store) else {
        return false;
    };
    let mentioned = mentions.get(&row.url).and_then(|msg| parse_utc(msg));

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

    for result in rows.iter().filter(|result| result.team) {
        if store.get(&result.url).map(|(name, _)| name.as_str()) != Some("unsilenced") {
            urls.insert(result.url.clone());
        }
    }

    urls.into_iter()
        .filter(|unit| is_github_item(unit))
        .collect()
}

fn signature(urls: &[String], rows: &[Row]) -> String {
    let updated: BTreeMap<&str, &str> = rows
        .iter()
        .map(|result| {
            (
                result.url.as_str(),
                result.updated_at.as_deref().unwrap_or(""),
            )
        })
        .collect();

    urls.iter()
        .map(|unit| {
            format!(
                "{unit} {}",
                updated.get(unit.as_str()).copied().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a scan at `at` is within `MAX_AGE_MS` of `now`; a stamp further ahead than that is not trusted.
const fn is_young(at: u64, now: u64) -> bool {
    if at <= now {
        now.saturating_sub(at) < MAX_AGE_MS
    } else {
        at.saturating_sub(now) <= MAX_AGE_MS
    }
}

/// The newest mention per watched URL, from this scan or the last; URLs no longer watched are dropped.
fn keep_newest(
    previous: &BTreeMap<String, String>,
    found: &BTreeMap<String, String>,
    urls: &[String],
) -> BTreeMap<String, String> {
    let when = |ticket: &String| parse_utc(ticket).unwrap_or(0);

    urls.iter()
        .filter_map(|unit| {
            let newest = [previous.get(unit), found.get(unit)]
                .into_iter()
                .flatten()
                .reduce(|arg, second| {
                    if when(second) > when(arg) {
                        second
                    } else {
                        arg
                    }
                })?;

            Some((unit.clone(), newest.clone()))
        })
        .collect()
}

fn unlisted(store: &Store, rows: &[Row]) -> Vec<Row> {
    store
        .iter()
        .filter(|(url, (state, _))| state == "silenced" && !rows.iter().any(|row| &row.url == url))
        .map(|(url, _)| Row {
            url: url.clone(),
            ..Row::default()
        })
        .collect()
}

/// `silence ls`: one `url<TAB>since` line per silenced row, or `nothing silenced`.
fn ls(env: &Env, server: &dyn Server, io: &mut Io<'_>) -> Exit {
    let held = held_worklist(server);
    let prs = held_lists(server);
    let meta = env.meta();
    let store = read_store(&meta);
    let mentions = read_mentions(&meta).by_url;
    let mut rows = listed_rows(&prs, held.as_ref());

    if unknown(held.as_ref()) || prs.prs.is_none() || prs.reviews.is_none() {
        rows.extend(unlisted(&store, &rows));
    }
    let lines: Vec<String> = rows
        .iter()
        .filter(|result| is_silenced(result, &store, &mentions))
        .map(|result| {
            format!(
                "{}\t{}",
                result.url,
                store
                    .get(&result.url)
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

/// `silence toggle <url> [--on]`: flip one item, or with `--on` silence it whatever it was, and say which way it went
/// (on stderr: stdout carries only `ls`).
fn toggle(env: &Env, server: &dyn Server, url: &str, on: bool, io: &mut Io<'_>) -> Exit {
    let meta = env.meta();
    let held = held_worklist(server);
    let prs = held_lists(server);

    match toggle_url(&meta, &prs, held.as_ref(), (url, on), io.now_ms).map_err(SilenceError::from) {
        Ok(state) => finish(&writeln!(io.err, "{state} {url}")),
        Err(event) => fail(
            io,
            &format!("could not save the silence for {url}: {event}"),
        ),
    }
}

/// The links among `urls` that are silenced now: the toggles and the team reviews no mention has lifted.
#[must_use]
pub fn silenced_among(
    meta: &Path,
    prs: &Lists,
    held: Option<&Value>,
    urls: &[String],
) -> std::collections::HashSet<String> {
    let store = read_store(meta);
    let mentions = read_mentions(meta).by_url;
    let rows = listed_rows(prs, held);

    rows.iter()
        .filter(|row| urls.contains(&row.url) && is_silenced(row, &store, &mentions))
        .map(|row| row.url.clone())
        .collect()
}

/// `silence toggle` for one item: returns the new state's word.
///
/// # Errors
///
/// The file could not be read or written.
pub fn toggle_url(
    meta: &Path,
    prs: &Lists,
    held: Option<&Value>,
    (url, on): (&str, bool),
    now_ms: u64,
) -> std::io::Result<&'static str> {
    let row = listed_rows(prs, held)
        .into_iter()
        .find(|result| result.url == url)
        .or_else(|| {
            held.map(|_| Row {
                url: url.to_owned(),
                ..Row::default()
            })
        })
        .ok_or_else(|| std::io::Error::other("the work list is unavailable"))?;

    toggle_store(meta, prs, held, (&row, on), now_ms).map_err(std::io::Error::other)
}

fn toggle_store(
    meta: &Path,
    prs: &Lists,
    held: Option<&Value>,
    (row, on): (&Row, bool),
    now_ms: u64,
) -> Result<&'static str, SilenceError> {
    let path = meta.join("silenced.json");
    std::fs::create_dir_all(meta).map_err(|event| event.to_string())?;
    let _lock = StateLock::acquire(
        &meta.join("silenced.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(|event| event.to_string())?;
    let store = read_store_for_write(&path)?;
    let mentions = read_mentions(meta).by_url;
    let now = i64::try_from(now_ms)
        .ok()
        .and_then(ob_refresh::prlist_rows::iso)
        .ok_or("the clock is out of range")?;
    // with no list to compare against, keep every entry rather than drop what an unread list holds
    let mut next: Store = listed_urls(prs, held).map_or_else(
        || store.clone(),
        |urls| {
            Store(
                store
                    .iter()
                    .filter(|(unit, _)| urls.contains(unit))
                    .cloned()
                    .collect(),
            )
        },
    );
    let state = if !on && is_silenced(row, &store, &mentions) {
        "unsilenced"
    } else {
        "silenced"
    };

    next.insert(row.url.clone(), (state.to_owned(), now));
    let items: Map<String, Value> = next
        .iter()
        .map(|(unit, (name, at))| (unit.clone(), json!({ "state": name, "at": at })))
        .collect();

    ob_fs::write_json(&path, &json!({ "items": items })).map_err(|event| event.to_string())?;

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
                .filter_map(|(key_k, value)| Some((key_k.clone(), value.as_str()?.to_owned())))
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
fn local_scan(
    urls: &[String],
    meta: &Path,
    now_ms: i64,
) -> Result<BTreeMap<String, String>, SilenceError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|event| event.to_string())?;
    let user_failed = |event: &dyn std::fmt::Display| format!("gh api user failed: {event}");

    runtime
        .block_on(tokio::time::timeout(SCAN_TIMEOUT, async {
            let gate = std::sync::Arc::new(RateGate::for_process(system_clock()));
            let gh = GhClient::connect(ClientConfig::default(), gate)
                .await
                .map_err(|event| user_failed(&event))?;
            let values = Values::new(meta);
            let vars = |key: &str| std::env::var(key).ok();
            let me = if let Some(me) = gh_facts::kept_login(&values, &vars, now_ms) {
                me
            } else {
                let reply = gh
                    .get("/user", &[])
                    .await
                    .map_err(|event| user_failed(&event))?;
                let me = serde_json::from_str::<Value>(&reply.body)
                    .ok()
                    .and_then(|value| text(&value, "login"))
                    .filter(|line| reply.status == 200 && !line.is_empty())
                    .ok_or_else(|| user_failed(&format!("HTTP {}", reply.status)))?;
                gh_facts::keep_login(&values, &vars, now_ms, &me);
                me
            };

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

fn unseen(urls: &[String], rows: &[Row], blind: bool) -> bool {
    urls.iter()
        .filter(|unit| !(blind && unit.contains("/issues/")))
        .any(|unit| {
            !rows.iter().any(|result| {
                &result.url == unit
                    && result
                        .updated_at
                        .as_deref()
                        .is_some_and(|ticket| !ticket.is_empty())
            })
        })
}

/// `silence refresh`: scans every watched URL for a mention into `mentions.json`.
///
/// Skipped while no watched item changed and the last scan is young and good. A failed scan keeps the last
/// mentions and records why.
fn refresh(env: &Env, server: &dyn Server, io: &mut Io<'_>) -> Exit {
    let meta = env.meta();
    let now = io.now_ms;
    let held = held_worklist(server);
    let prs = held_lists(server);
    let rows = listed_rows(&prs, held.as_ref());
    let urls = watched_urls(&rows, &read_store(&meta));
    let sig = signature(&urls, &rows);
    let old = read_mentions(&meta);
    // an item no tab lists has no update time to watch, so its set is scanned every time
    let kept = !unseen(&urls, &rows, unknown(held.as_ref()))
        && old.error.is_none()
        && old.signature.as_deref() == Some(sig.as_str())
        && is_young(old.at, now);
    let cache = if kept {
        old
    } else {
        let found = if urls.is_empty() {
            Ok(BTreeMap::new())
        } else {
            served_scan(server, &urls)
                .unwrap_or_else(|| local_scan(&urls, &meta, i64::try_from(now).unwrap_or_default()))
        };
        let cache = match found {
            Ok(found) => Mentions {
                at: now,
                by_url: {
                    let mut kept = if listed_urls(&prs, held.as_ref()).is_none() {
                        old.by_url.clone()
                    } else {
                        BTreeMap::new()
                    };
                    kept.extend(keep_newest(&old.by_url, &found, &urls));
                    kept
                },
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

        if let Err(event) = write_mentions(&meta, &cache) {
            return fail(io, &event.to_string());
        }
        cache
    };
    let why = cache
        .error
        .as_deref()
        .map_or(String::new(), |event| format!("; {event}"));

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
#[must_use]
pub fn run(env: &Env, server: &dyn Server, args: &[&str], io: &mut Io<'_>) -> Exit {
    match args {
        [] | ["ls"] => ls(env, server, io),
        ["refresh"] => refresh(env, server, io),
        ["toggle", url] => toggle(env, server, url, false, io),
        ["toggle", url, "--on"] => toggle(env, server, url, true, io),
        _ => fail(io, USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_only_a_scoped_work_list_holds_counts_as_listed() {
        let list = || Some(std::sync::Arc::new(json!({"at":1,"rows":[]})));
        let lists = Lists {
            prs: list(),
            reviews: list(),
        };
        let held = json!({"at":1,"rows":[],"notes":[],"listedElsewhere":["u2"]});

        let urls = listed_urls(&lists, Some(&held)).expect("every list read");

        assert!(urls.contains("u2"), "{urls:?}");
    }
}
