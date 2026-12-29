use std::fs::File;
use std::io::{ErrorKind, Seek as _, SeekFrom};
use std::path::Path;

use ob_proto::history::{CallRecord, HistoryRecord, JobRecord};
use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{AnalyticsError, Source};

struct Fresh {
    bytes: Vec<u8>,
    start: u64,
}

fn hash(line: &[u8]) -> Vec<u8> {
    Sha256::digest(line).to_vec()
}

/// Where a log was read up to: the end of its last whole line, and that line's length and hash, so a
/// trimmed or rewritten log is told from an appended one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resume {
    offset: u64,
    len: u64,
    hash: Vec<u8>,
}

impl Resume {
    /// The whole lines of `log` and where they end; a missing log holds none.
    #[must_use]
    pub fn read(log: &Path) -> (Vec<u8>, Self) {
        whole(std::fs::read(log).unwrap_or_default(), 0)
    }

    /// The whole lines appended to `log` since, and where they end; none when the line this stopped
    /// after is no longer in its place, so the log must be read again.
    #[must_use]
    pub fn appended(&self, log: &Path) -> Option<(Vec<u8>, Self)> {
        let mut file = File::open(log).ok()?;
        let bytes = self.after(&mut file).ok()??;

        Some(match whole(bytes, self.offset) {
            (bytes, _) if bytes.is_empty() => (bytes, self.clone()),
            next => next,
        })
    }

    fn after(&self, file: &mut File) -> std::io::Result<Option<Vec<u8>>> {
        let Some(from) = self.offset.checked_sub(self.len) else {
            return Ok(None);
        };
        let mut bytes = read_from(file, from)?;
        let len = usize::try_from(self.len).unwrap_or(usize::MAX);
        if bytes.get(..len).is_none_or(|line| hash(line) != self.hash) {
            return Ok(None);
        }
        bytes.drain(..len);

        Ok(Some(bytes))
    }
}

/// `bytes`, read from `start`, cut after their last newline.
fn whole(mut bytes: Vec<u8>, start: u64) -> (Vec<u8>, Resume) {
    let end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at.saturating_add(1));
    bytes.truncate(end);
    let line = bytes
        .split_inclusive(|byte| *byte == b'\n')
        .next_back()
        .unwrap_or_default();
    let resume = Resume {
        offset: start.saturating_add(u64::try_from(end).unwrap_or(u64::MAX)),
        len: u64::try_from(line.len()).unwrap_or_default(),
        hash: hash(line),
    };

    (bytes, resume)
}

pub(crate) fn read_cursor(
    db: &Connection,
    source: &Source,
) -> Result<Option<Resume>, AnalyticsError> {
    let found = db
        .query_row(
            "SELECT offset, len, hash FROM cursor WHERE source = ?1",
            [source.key()],
            |row| {
                Ok(Resume {
                    offset: row.get::<_, i64>(0)?.unsigned_abs(),
                    len: row.get::<_, i64>(1)?.unsigned_abs(),
                    hash: row.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(found)
}

fn read_from(file: &mut File, offset: u64) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    std::io::copy(file, &mut bytes)?;
    Ok(bytes)
}

fn fresh(file: &mut File, cursor: Option<&Resume>) -> std::io::Result<Fresh> {
    let Some(cursor) = cursor else {
        return Ok(Fresh {
            bytes: read_from(file, 0)?,
            start: 0,
        });
    };
    if let Some(bytes) = cursor.after(file)? {
        return Ok(Fresh {
            bytes,
            start: cursor.offset,
        });
    }
    let mut bytes = read_from(file, 0)?;
    let mut end = 0_usize;
    let mut seen = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        end = end.saturating_add(line.len());
        if hash(line) == cursor.hash {
            seen = end;
        }
    }
    bytes.drain(..seen);
    Ok(Fresh {
        bytes,
        start: u64::try_from(seen).unwrap_or(u64::MAX),
    })
}

fn word(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn insert_job(tx: &Transaction<'_>, row: &JobRecord) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO job (ts, at_ms, job, ms, outcome, exit, cpu_ms, children, gh)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            int(row.at / 1000),
            int(row.at),
            row.job,
            row.ms.as_f64(),
            word(&row.outcome),
            row.exit,
            row.cpu_ms.as_ref().and_then(serde_json::Number::as_f64),
            row.children.map(int),
            row.gh.map(int),
        ],
    )
}

fn insert_call(tx: &Transaction<'_>, row: &CallRecord) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO call (ts, at_ms, ws, cmd, flags, argc, ms, surface, caller, route, outcome, exit)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
        int(row.at / 1000),
        int(row.at),
        row.ws,
        row.cmd.join(" "),
        row.flags.join(" "),
        int(row.argc),
        row.ms.as_f64(),
        word(&row.surface),
        word(&row.caller),
        row.route.as_ref().map(word),
        row.outcome.as_ref().map(word),
        row.exit,
        ],
    )
}

fn insert_click(
    tx: &Transaction<'_>,
    row: &ob_proto::clicks::ClickRecord,
) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO click (ts, at_ms, id, screen, input) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            int(row.at / 1000),
            int(row.at),
            row.id,
            row.screen,
            row.input.as_str(),
        ],
    )
}

#[derive(Deserialize)]
struct Stamp {
    at: f64,
    kind: String,
}

fn insert_line(tx: &Transaction<'_>, dir: &str, ws: &str, line: &[u8]) -> rusqlite::Result<usize> {
    let Ok(text) = std::str::from_utf8(line) else {
        return Ok(0);
    };
    let Ok(stamp) = serde_json::from_str::<Stamp>(text) else {
        return Ok(0);
    };
    tx.execute(
        "INSERT INTO record (ts, dir, ws, kind, line) VALUES (CAST(?1 / 1000 AS INTEGER), ?2, ?3, ?4, ?5)",
        params![stamp.at, dir, ws, stamp.kind, text.trim_end()],
    )
}

fn insert(tx: &Transaction<'_>, source: &Source, line: &[u8]) -> rusqlite::Result<usize> {
    if let Source::Lines { dir, ws } = source {
        return insert_line(tx, dir, ws, line);
    }
    if matches!(source, Source::Clicks) {
        return serde_json::from_slice(line).map_or(Ok(0), |row| insert_click(tx, &row));
    }
    match (source, serde_json::from_slice(line)) {
        (Source::Jobs, Ok(HistoryRecord::Job(row))) => insert_job(tx, &row),
        (Source::Calls, Ok(HistoryRecord::Call(row))) => insert_call(tx, &row),
        _ => Ok(0),
    }
}

pub(crate) fn ingest(
    db: &mut Connection,
    source: &Source,
    log: &Path,
) -> Result<u64, AnalyticsError> {
    let mut file = match File::open(log) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(err.into()),
    };
    let cursor = read_cursor(db, source)?;
    let Fresh { bytes, start } = fresh(&mut file, cursor.as_ref())?;

    let tx = db.transaction()?;
    let mut added = 0_u64;
    let mut offset = start;
    let mut last = None;
    for line in bytes
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
    {
        added = added.saturating_add(u64::try_from(insert(&tx, source, line)?).unwrap_or_default());
        offset = offset.saturating_add(u64::try_from(line.len()).unwrap_or_default());
        last = Some(line);
    }
    if let Some(line) = last {
        tx.execute(
            "INSERT OR REPLACE INTO cursor (source, offset, len, hash) VALUES (?1, ?2, ?3, ?4)",
            params![
                source.key(),
                int(offset),
                int(u64::try_from(line.len()).unwrap_or_default()),
                hash(line),
            ],
        )?;
    }
    tx.commit()?;
    Ok(added)
}
