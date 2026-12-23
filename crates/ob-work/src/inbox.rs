//! `overbridge inbox read [--peek] [--json] | push --category <c> --summary <text> [--body <text>] [--id <id>]`: the workspace inbox.
//!
//! The file is `<meta>/inbox/<ws>.json` under the same `mkdir` lock the TypeScript watch writers take (`src/inbox-store.ts`), so both sides
//! can write it at once. A number that is not a whole non-negative one is read as absent, and an event without a whole `atMs` is dropped.

use std::fs::{self, DirBuilder};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ob_cli::Env;
use ob_fs::{Pace as _, SystemPace};
use serde::Serialize;
use serde_json::{Value, json};

use crate::phase::in_state;
use crate::{Exit, Io};

/// Each category with its priority: lower acts first.
const CATEGORIES: [(&str, u8); 6] = [
    ("conflict", 0),
    ("ci-failure", 1),
    ("review-feedback", 2),
    ("check-result", 3),
    ("next-stack", 5),
    ("info", 6),
];

/// A read event stays in the file this long before a read prunes it.
const READ_KEPT_MS: u64 = 24 * 60 * 60 * 1000;

/// How long the lock is waited for, when it counts as abandoned, and how often it is tried.
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(10);

const USAGE: &str = "usage: overbridge inbox read [--peek] [--json] [--ws name]\n       overbridge inbox push --category <conflict|ci-failure|review-feedback|check-result|next-stack|info> --summary <text> [--body <text>] [--id <id>] [--ws name]";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    id: String,
    category: String,
    priority: u8,
    at_ms: u64,
    summary: String,
    body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    report_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    read_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    attempts: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gave_up_at_ms: Option<u64>,
}

fn priority_of(category: &str) -> Option<u8> {
    CATEGORIES
        .iter()
        .find_map(|(name, priority)| (*name == category).then_some(*priority))
}

/// One event of the file, or none when a required field is missing or of the wrong type.
fn parse_event(value: &Value) -> Option<Event> {
    let text = |key: &str| value.get(key)?.as_str().map(str::to_owned);
    let number = |key: &str| value.get(key)?.as_u64();
    let category = text("category")?;

    Some(Event {
        id: text("id")?,
        priority: priority_of(&category)?,
        category,
        at_ms: number("atMs")?,
        summary: text("summary")?,
        body: text("body").unwrap_or_default(),
        report_path: text("reportPath"),
        read_at_ms: number("readAtMs"),
        attempts: number("attempts"),
        retry_at_ms: number("retryAtMs"),
        gave_up_at_ms: number("gaveUpAtMs"),
    })
}

fn read_events(file: &Path) -> Vec<Event> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|root| {
            root.get("events")?
                .as_array()
                .map(|events| events.iter().filter_map(parse_event).collect())
        })
        .unwrap_or_default()
}

/// The unread events, most urgent first, then oldest first.
fn unread(events: &[Event]) -> Vec<Event> {
    let mut found: Vec<Event> = events
        .iter()
        .filter(|event| event.read_at_ms.is_none())
        .cloned()
        .collect();

    found.sort_by_key(|event| (event.priority, event.at_ms));

    found
}

fn render(events: &[Event]) -> String {
    events
        .iter()
        .map(|event| {
            let body = event.body.trim();
            let body = if body.is_empty() {
                String::new()
            } else {
                format!("\n{}", event.body.trim_end())
            };
            let report = event
                .report_path
                .as_deref()
                .filter(|path| !path.is_empty())
                .map_or_else(String::new, |path| format!("\nfull output: {path}"));

            format!("[{}] {}{body}{report}", event.category, event.summary)
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn lock_is_stale(lock: &Path) -> bool {
    fs::metadata(lock)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > LOCK_STALE)
}

/// Run `change` over the file's events under the lock; false when the lock was not got in time.
fn update(file: &Path, change: impl FnOnce(Vec<Event>) -> Vec<Event>) -> bool {
    let lock: PathBuf = PathBuf::from(format!("{}.lock", file.display()));
    let Some(dir) = file.parent() else {
        return false;
    };

    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let pace = SystemPace;
    let start = pace.now();
    let deadline = start.checked_add(LOCK_WAIT).unwrap_or(start);

    while DirBuilder::new().create(&lock).is_err() {
        if lock_is_stale(&lock) {
            drop(fs::remove_dir(&lock));
        }
        if pace.now() >= deadline {
            return false;
        }
        pace.pause(LOCK_POLL);
    }
    let next = change(read_events(file));

    if next.is_empty() {
        drop(fs::remove_file(file));
    } else {
        let text = format!("{}\n", json!({ "events": next }));

        drop(ob_fs::write_atomic_mode(file, text.as_bytes(), 0o600));
    }
    drop(fs::remove_dir(&lock));

    true
}

/// The parsed words, or none for anything Node's `parseArgs` would refuse.
#[derive(Debug, Default)]
struct Flags {
    peek: bool,
    json: bool,
    category: Option<String>,
    summary: Option<String>,
    body: Option<String>,
    id: Option<String>,
    ws: Option<String>,
}

/// An option's value: the text after `=`, else the next word unless it looks like an option.
fn value_of<'words>(
    inline: Option<String>,
    rest: &mut impl Iterator<Item = &'words str>,
) -> Option<String> {
    inline.or_else(|| {
        rest.next()
            .filter(|next| !next.starts_with('-'))
            .map(str::to_owned)
    })
}

fn parse(words: &[&str]) -> Option<Flags> {
    let mut flags = Flags::default();
    let mut rest = words.iter().copied();

    while let Some(word) = rest.next() {
        let named = word.strip_prefix("--")?;
        let (name, inline) = match named.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (named, None),
        };

        match name {
            "peek" if inline.is_none() => flags.peek = true,
            "json" if inline.is_none() => flags.json = true,
            "category" => flags.category = Some(value_of(inline, &mut rest)?),
            "summary" => flags.summary = Some(value_of(inline, &mut rest)?),
            "body" => flags.body = Some(value_of(inline, &mut rest)?),
            "id" => flags.id = Some(value_of(inline, &mut rest)?),
            "ws" => flags.ws = Some(value_of(inline, &mut rest)?),
            _ => return None,
        }
    }

    Some(flags)
}

fn refuse(io: &mut Io<'_>, text: &str) -> Exit {
    drop(writeln!(io.err, "{text}"));

    Exit::Code(1)
}

/// What an event's typed delivery has recorded: the refusal backoff, the give-up and the read mark.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Delivery {
    /// When the event was stored.
    pub at_ms: Option<u64>,
    pub read_at_ms: Option<u64>,
    pub attempts: Option<u64>,
    pub retry_at_ms: Option<u64>,
    pub gave_up_at_ms: Option<u64>,
}

/// A check-result event a watch tick records before it delivers the batch.
#[derive(Debug, Clone, Copy)]
pub struct CheckResultEvent<'event> {
    pub id: &'event str,
    pub at_ms: u64,
    pub summary: &'event str,
    pub body: &'event str,
    pub report_path: Option<&'event str>,
}

fn inbox_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("inbox").join(format!("{ws}.json"))
}

/// Store `event` for `ws` unless one with its id is there; false when the lock was not got.
#[must_use]
pub fn store_check_result(meta: &Path, ws: &str, event: &CheckResultEvent<'_>) -> bool {
    let new = Event {
        id: event.id.to_owned(),
        category: "check-result".to_owned(),
        priority: 3,
        at_ms: event.at_ms,
        summary: event.summary.to_owned(),
        body: event.body.to_owned(),
        report_path: event.report_path.map(str::to_owned),
        read_at_ms: None,
        attempts: None,
        retry_at_ms: None,
        gave_up_at_ms: None,
    };

    update(&inbox_file(meta, ws), |mut all| {
        if all.iter().all(|known| known.id != new.id) {
            all.push(new);
        }

        all
    })
}

/// What was recorded for event `id` of `ws`, none when it is not stored.
#[must_use]
pub fn delivery_of(meta: &Path, ws: &str, id: &str) -> Option<Delivery> {
    read_events(&inbox_file(meta, ws))
        .into_iter()
        .find(|event| event.id == id)
        .map(|event| Delivery {
            at_ms: Some(event.at_ms),
            read_at_ms: event.read_at_ms,
            attempts: event.attempts,
            retry_at_ms: event.retry_at_ms,
            gave_up_at_ms: event.gave_up_at_ms,
        })
}

/// Set what was recorded for event `id` of `ws`: `mark` returns the new record from the old one. False when the lock was not got.
#[must_use]
pub fn mark_delivery(
    meta: &Path,
    ws: &str,
    id: &str,
    mark: impl FnOnce(Delivery) -> Delivery,
) -> bool {
    update(&inbox_file(meta, ws), |all| {
        let mut mark = Some(mark);

        all.into_iter()
            .map(|mut event| {
                if event.id == id
                    && let Some(mark) = mark.take()
                {
                    let next = mark(Delivery {
                        at_ms: Some(event.at_ms),
                        read_at_ms: event.read_at_ms,
                        attempts: event.attempts,
                        retry_at_ms: event.retry_at_ms,
                        gave_up_at_ms: event.gave_up_at_ms,
                    });

                    event.read_at_ms = next.read_at_ms;
                    event.attempts = next.attempts;
                    event.retry_at_ms = next.retry_at_ms;
                    event.gave_up_at_ms = next.gave_up_at_ms;
                }

                event
            })
            .collect()
    })
}

/// `overbridge inbox`: `args` are the words after the command name.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let (sub, rest) = args
        .split_first()
        .map_or((None, &[][..]), |(sub, rest)| (Some(*sub), rest));
    let flags = parse(rest);

    let (Some(flags), Some(sub @ ("read" | "push"))) = (flags, sub) else {
        return refuse(io, USAGE);
    };
    let Some(ws) = flags.ws.clone().or_else(|| env.name.clone()) else {
        return refuse(
            io,
            "overbridge: not inside a workspace; cd into one or pass --ws <name>",
        );
    };

    if !in_state(env, &ws) {
        return refuse(io, &format!("overbridge: no workspace '{ws}'"));
    }
    let file = env.meta().join("inbox").join(format!("{ws}.json"));

    if sub == "read" {
        return read(&file, &flags, io);
    }

    push(&file, &ws, flags, io)
}

/// `events` with `ids` marked read at `now`, and the ones read a day ago or more dropped.
fn marked_read(events: Vec<Event>, ids: &[String], now: u64) -> Vec<Event> {
    events
        .into_iter()
        .map(|mut event| {
            if event.read_at_ms.is_none() && ids.contains(&event.id) {
                event.read_at_ms = Some(now);
            }

            event
        })
        .filter(|event| {
            event
                .read_at_ms
                .is_none_or(|at| now.saturating_sub(at) < READ_KEPT_MS)
        })
        .collect()
}

fn read(file: &Path, flags: &Flags, io: &mut Io<'_>) -> Exit {
    let events = unread(&read_events(file));

    if !flags.peek && !events.is_empty() {
        let now = io.now_ms;
        let ids: Vec<String> = events.iter().map(|event| event.id.clone()).collect();

        let _marked = update(file, |all| marked_read(all, &ids, now));
    }
    let line = if flags.json {
        json!(events).to_string()
    } else if events.is_empty() {
        "inbox: nothing unread".to_owned()
    } else {
        render(&events)
    };

    drop(writeln!(io.out, "{line}"));

    Exit::Code(0)
}

fn push(file: &Path, ws: &str, flags: Flags, io: &mut Io<'_>) -> Exit {
    let (Some(category), Some(summary)) = (
        flags.category.filter(|text| !text.is_empty()),
        flags.summary.filter(|text| !text.is_empty()),
    ) else {
        return refuse(io, USAGE);
    };
    let Some(priority) = priority_of(&category) else {
        return refuse(io, USAGE);
    };
    let event = Event {
        id: flags
            .id
            .unwrap_or_else(|| format!("{category}:{}", io.now_ms)),
        category: category.clone(),
        priority,
        at_ms: io.now_ms,
        summary,
        body: flags.body.unwrap_or_default(),
        report_path: None,
        read_at_ms: None,
        attempts: None,
        retry_at_ms: None,
        gave_up_at_ms: None,
    };
    let stored = update(file, |mut all| {
        if all.iter().all(|known| known.id != event.id) {
            all.push(event.clone());
        }

        all
    });

    if !stored {
        return refuse(io, "the inbox is locked; try again");
    }
    drop(writeln!(
        io.out,
        "inbox: pushed {category} (priority {priority}) to {ws}"
    ));

    Exit::Code(0)
}
