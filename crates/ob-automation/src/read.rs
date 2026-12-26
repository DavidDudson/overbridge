//! The paged, filtered read, newest first. A segment's mtime bounds every time in it, so the walk stops at the first
//! segment too old to matter and a line is parsed only when its text can match.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader};
use std::path::Path;
use std::str::FromStr;
use std::time::UNIX_EPOCH;

use ob_units::Millis;

use crate::entry::{Entry, Outcome};
use crate::store::{Log, Stream};

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 500;
/// How far a file's clock or a racing writer's stamp may be off.
const SLACK_MS: u64 = 60_000;

/// Where the next page starts: after this entry, going back in time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    at: u64,
    id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorError;

impl fmt::Display for CursorError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("not a cursor a page gave")
    }
}

impl std::error::Error for CursorError {}

impl FromStr for Cursor {
    type Err = CursorError;

    fn from_str(text: &str) -> Result<Self, CursorError> {
        let (at, id) = text.split_once(':').ok_or(CursorError)?;

        Ok(Self {
            at: at.parse().ok().ok_or(CursorError)?,
            id: id.to_owned(),
        })
    }
}

impl fmt::Display for Cursor {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}:{}", self.at, self.id)
    }
}

/// What to read. Every field narrows.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub since: Option<Millis>,
    pub until: Option<Millis>,
    pub workspace: Option<String>,
    pub action: Option<String>,
    pub outcome: Option<Outcome>,
    /// `DEFAULT_LIMIT` when absent, capped at `MAX_LIMIT`.
    pub limit: Option<usize>,
    pub cursor: Option<Cursor>,
}

impl Query {
    /// The quoted values a matching line must hold.
    fn needles(&self) -> Vec<String> {
        [
            self.workspace.as_deref(),
            self.action.as_deref(),
            self.outcome.map(Outcome::word),
        ]
        .into_iter()
        .flatten()
        .filter_map(|value| serde_json::to_string(value).ok())
        .collect()
    }

    fn matches(&self, entry: &Entry, floor: u64) -> bool {
        entry.at >= floor
            && self
                .until
                .is_none_or(|until| entry.began() <= u64::from(until))
            && self
                .workspace
                .as_ref()
                .is_none_or(|ws| entry.workspace.as_ref() == Some(ws))
            && self
                .action
                .as_ref()
                .is_none_or(|action| &entry.action == action)
            && self.outcome.is_none_or(|outcome| entry.outcome == outcome)
            && self
                .cursor
                .as_ref()
                .is_none_or(|cursor| (entry.began(), &entry.id) < (cursor.at, &cursor.id))
    }

    /// The newest time a wanted entry can have.
    fn ceiling(&self) -> u64 {
        let until = self.until.map_or(u64::MAX, u64::from);

        self.cursor
            .as_ref()
            .map_or(until, |cursor| cursor.at.min(until))
    }
}

/// Entries newest first by when each began, and the cursor of the older ones when there are any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next: Option<Cursor>,
}

/// The newest `room` entries seen so far.
struct Newest {
    room: usize,
    kept: BTreeMap<(u64, String), Entry>,
}

impl Newest {
    fn offer(&mut self, entry: Entry) {
        self.kept.insert((entry.began(), entry.id.clone()), entry);

        if self.kept.len() > self.room {
            self.kept.pop_first();
        }
    }

    /// Whether nothing written by `written` can still get in.
    fn past(&self, written: u64) -> bool {
        self.kept.len() == self.room
            && self
                .kept
                .first_key_value()
                .is_some_and(|((at, _), _)| written.saturating_add(SLACK_MS) < *at)
    }
}

pub(crate) fn page(log: &Log, query: &Query, at: Millis) -> Page {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let floor = log.oldest_kept(at).max(query.since.map_or(0, u64::from));
    let mut newest = Newest {
        room: limit.saturating_add(1),
        kept: BTreeMap::new(),
    };

    // The open runs first: one closed while this reads is then seen twice, never lost, and its id keeps it once.
    log.open_runs()
        .into_values()
        .filter(|entry| query.matches(entry, floor))
        .for_each(|entry| newest.offer(entry));
    for stream in [Stream::Events, Stream::Idle] {
        scan(log, stream, query, floor, &mut newest);
    }

    let mut entries: Vec<Entry> = newest.kept.into_values().rev().collect();
    let more = entries.len() > limit;
    entries.truncate(limit);
    let next = entries.last().filter(|_| more).map(|last| Cursor {
        at: last.began(),
        id: last.id.clone(),
    });

    Page { entries, next }
}

/// Offer the stream's matching entries, newest segment first, until the rest are too old.
fn scan(log: &Log, stream: Stream, query: &Query, floor: u64, newest: &mut Newest) {
    let needles = query.needles();

    for (_, path) in log.segments(stream).into_iter().rev() {
        let written = written_ms(&path);

        if written.saturating_add(SLACK_MS) < floor || newest.past(written) {
            break;
        }
        // Idle runs close out of time order, so only an events segment's first line bounds the rest.
        if stream == Stream::Events && starts_after(&path, query.ceiling()) {
            continue;
        }
        lines(&path)
            .filter(|line| needles.iter().all(|needle| line.contains(needle)))
            .filter_map(|line| serde_json::from_str::<Entry>(&line).ok())
            .filter(|entry| query.matches(entry, floor))
            .for_each(|entry| newest.offer(entry));
    }
}

fn lines(path: &Path) -> impl Iterator<Item = String> {
    File::open(path)
        .ok()
        .into_iter()
        .flat_map(|file| BufReader::new(file).split(b'\n'))
        .map_while(Result::ok)
        .filter_map(|line| String::from_utf8(line).ok())
}

fn starts_after(path: &Path, ceiling: u64) -> bool {
    lines(path)
        .find_map(|line| serde_json::from_str::<Entry>(&line).ok())
        .is_some_and(|first| first.at > ceiling.saturating_add(SLACK_MS))
}

/// The file's last write, or `u64::MAX` when it cannot be told, so the segment is still read.
fn written_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(u64::MAX)
}
