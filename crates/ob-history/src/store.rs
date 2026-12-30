//! The jsonl stores: one file per workspace, one record per line, read as a stream.

use crate::num;
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, ErrorKind};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::hooks::Stages;
use crate::record::Record;

/// A history file is cut to its newest half once it passes this size.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Appends `record` to `file`, then cuts the file to its newest half when it has passed 4 MiB. A failed cut leaves the file whole.
///
/// # Errors
/// When the record cannot be appended.
pub fn append_record<T: serde::Serialize>(file: &Path, record: &T) -> Result<(), ob_fs::FsError> {
    ob_fs::append(file, &[record])?;

    if fs::metadata(file).is_ok_and(|meta| meta.len() > MAX_FILE_BYTES) {
        drop(cut_to_newest_half(file));
    }

    Ok(())
}

fn cut_to_newest_half(file: &Path) -> std::io::Result<()> {
    let text = fs::read_to_string(file)?;
    let lines: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

    ob_fs::write_atomic_mode(file, format!("{kept}\n").as_bytes(), 0o600)
        .map_err(std::io::Error::other)
}

/// The fields of a record the folds read. Every other field, and every other kind, is ignored.
#[derive(Debug, Default, Deserialize)]
pub struct Line<'a> {
    #[serde(borrow)]
    pub kind: Option<Cow<'a, str>>,
    pub at: Option<f64>,
    #[serde(borrow)]
    pub event: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub tool: Option<Cow<'a, str>>,
    #[serde(borrow)]
    pub hook: Option<Cow<'a, str>>,
    pub ms: Option<f64>,
    pub boot: Option<f64>,
    #[serde(borrow)]
    pub stages: Option<Stages<'a>>,
    #[serde(borrow)]
    pub outcome: Option<Cow<'a, str>>,
}

/// Record kinds the folds keep; a line of any other kind is dropped on read.
const KINDS: [&str; 22] = [
    "spawns",
    "usage-sample",
    "machine-sample",
    "limit-sample",
    "claude",
    "check",
    "check-reuse",
    "usage",
    "context",
    "subagent",
    "review",
    "review-outcome",
    "stage",
    "tasks",
    "turn",
    "reclaim",
    "audit",
    "denial",
    "request",
    "hook",
    "engine-error",
    "job",
];

/// `ws` as a file name: anything outside `[A-Za-z0-9_@.-]` becomes `_`.
#[must_use]
pub fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// `<dir>/<ws>.jsonl`.
#[must_use]
pub fn file_for(dir: &Path, ws: &str) -> PathBuf {
    dir.join(format!("{}.jsonl", safe_name(ws)))
}

/// Every workspace with a file in `dir`, sorted; empty when the directory is missing.
pub fn workspaces(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|err| err.file_name().into_string().ok())
        .filter_map(|func| func.strip_suffix(".jsonl").map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// What a source held when it was read: its newest row and how many rows it has, so appends and prunes both change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub last: i64,
    pub rows: i64,
}

pub trait Logs: Sync + std::fmt::Debug {
    fn workspaces(&self, dir: &str) -> Vec<String>;
    fn lines(&self, dir: &str, ws: &str) -> Vec<u8>;
    /// The stamp of `ws`, none when the source cannot tell without reading it.
    fn stamp(&self, _dir: &str, _ws: &str) -> Option<Stamp> {
        None
    }

    /// At least every line stamped at or after `since_ms`, in file order; older ones may come too, so
    /// filter what must not count. An implementation that drops older lines keeps every `stage` and
    /// `removed` record, the last turn and session boundaries and the oldest line.
    fn lines_since(&self, dir: &str, ws: &str, _since_ms: i64) -> Vec<u8> {
        self.lines(dir, ws)
    }

    /// At least every line stamped at or after `since_ms`, in file order, for a read that drops
    /// everything older, so it needs none of what [`Logs::lines_since`] keeps before the window.
    fn lines_from(&self, dir: &str, ws: &str, since_ms: i64) -> Vec<u8> {
        self.lines_since(dir, ws, since_ms)
    }

    /// The lines that start a skill or a session, however old. It may hold other lines too.
    fn skill_starts(&self, dir: &str, ws: &str) -> Vec<u8> {
        self.lines(dir, ws)
    }
}

/// How far before its window a view reads: a turn, a tool call or a review panel may begin that early.
pub const LOOKBACK_MS: f64 = 4.0 * 3_600_000.0;

#[derive(Debug, Clone, Copy)]
pub struct Files<'a>(pub &'a Path);

impl Logs for Files<'_> {
    fn workspaces(&self, dir: &str) -> Vec<String> {
        workspaces(&self.0.join(dir))
    }

    fn lines(&self, dir: &str, ws: &str) -> Vec<u8> {
        fs::read(file_for(&self.0.join(dir), ws)).unwrap_or_default()
    }
}

#[must_use]
pub fn records_in(logs: &dyn Logs, dir: &str, ws: &str) -> Vec<Record> {
    parse(&logs.lines(dir, ws))
}

/// The records of `ws` that can start a skill, however old.
#[must_use]
pub fn skill_records(logs: &dyn Logs, ws: &str) -> Vec<Record> {
    parse(&logs.skill_starts("history", ws))
}

/// The records a view over the window from `since` folds, with what [`Logs::lines_since`] keeps before it.
#[must_use]
pub fn records_since(logs: &dyn Logs, dir: &str, ws: &str, since: f64) -> Vec<Record> {
    parse(&logs.lines_since(dir, ws, num::to_i64(since - LOOKBACK_MS)))
}

pub(crate) fn parse(bytes: &[u8]) -> Vec<Record> {
    bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_str(String::from_utf8_lossy(line).trim_end()).ok())
        .collect()
}

#[must_use]
pub fn read_records_in(logs: &dyn Logs, dir: &str, ws: &str, since: f64) -> Vec<Record> {
    let mut records = parse(&logs.lines_from(dir, ws, num::to_i64(since)));
    records.retain(|record| record.at() >= since);
    records
}

pub fn for_each_in(
    logs: &dyn Logs,
    (dir, ws): (&str, &str),
    since: f64,
    needle: Option<&str>,
    func: impl FnMut(&Line<'_>),
) {
    scan(
        logs.lines_from(dir, ws, num::to_i64(since)).as_slice(),
        since,
        needle,
        func,
    );
}

/// Calls `f` for each record of `ws` at or after `since` (epoch ms), oldest first.
///
/// A missing file, a line that is not JSON and a record with no numeric `at` or an unknown kind are skipped. A line that
/// does not contain `needle` is skipped unparsed: pass text every wanted record holds, such as `"claude"`.
pub fn for_each(
    dir: &Path,
    ws: &str,
    since: f64,
    needle: Option<&str>,
    func: impl FnMut(&Line<'_>),
) {
    let Ok(file) = File::open(file_for(dir, ws)) else {
        return;
    };
    scan(BufReader::with_capacity(1 << 16, file), since, needle, func);
}

fn scan(
    mut reader: impl std::io::BufRead,
    since: f64,
    needle: Option<&str>,
    mut func: impl FnMut(&Line<'_>),
) {
    let mut buf = Vec::new();

    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        // invalid UTF-8 becomes U+FFFD, so one torn line costs one record
        let decoded = String::from_utf8_lossy(&buf);
        let text = decoded.trim_end();
        // a backslash may escape part of the needle (an escaped letter of the kind), so such a line is parsed, not skipped
        if text.is_empty()
            || needle.is_some_and(|count| !text.contains(count) && !text.contains('\\'))
        {
            continue;
        }
        let Ok(line) = serde_json::from_str::<Line<'_>>(text) else {
            continue;
        };
        let known = line.kind.as_deref().is_some_and(|key| KINDS.contains(&key));
        if known && line.at.is_some_and(|at| at >= since) {
            func(&line);
        }
    }
}

/// Every record of `ws` at or after `since`, in file order: a line that is not JSON, has no numeric `at` or is of an unknown
/// kind is dropped.
#[must_use]
pub fn read_records(dir: &Path, ws: &str, since: f64) -> Vec<Record> {
    let Ok(file) = File::open(file_for(dir, ws)) else {
        return Vec::new();
    };
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut buf = Vec::new();
    let mut out = Vec::new();

    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        let decoded = String::from_utf8_lossy(&buf);
        let text = decoded.trim_end();
        if text.is_empty() {
            continue;
        }
        if let Ok(record) = serde_json::from_str::<Record>(text)
            && record.at() >= since
        {
            out.push(record);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn an_append_past_the_limit_keeps_the_newest_half() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("w.jsonl");
        let filler = "x".repeat(700_000);

        for at in 1..=5 {
            append_record(
                &file,
                &serde_json::json!({ "kind": "stage", "at": at, "pad": filler }),
            )?;
        }
        assert_eq!(fs::read_to_string(&file)?.lines().count(), 5);
        append_record(
            &file,
            &serde_json::json!({ "kind": "stage", "at": 6, "pad": filler }),
        )?;

        let kept: Vec<i64> = fs::read_to_string(&file)?
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()?["at"].as_i64())
            .collect();

        assert_eq!(kept, [4, 5, 6]);

        Ok(())
    }

    #[test]
    fn safe_name_replaces_unsafe_characters() {
        assert_eq!(safe_name("a b/c@d.e-f_g"), "a_b_c@d.e-f_g");
    }

    #[test]
    fn an_escaped_kind_passes_the_needle() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let record = r#"{"kind":"\u0063laude","at":1}"#;
        fs::write(file_for(dir.path(), "w"), format!("{record}\n"))?;
        let mut count = 0;
        for_each(dir.path(), "w", 0.0, Some("\"claude\""), |_| count += 1);
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn a_line_of_invalid_utf8_costs_one_record() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut bytes =
            b"{\"kind\":\"claude\",\"at\":1}\n{\"kind\":\"claude\",\"at\":2,\"tool\":\"".to_vec();
        bytes.extend_from_slice(&[0xff, 0xfe]);
        bytes.extend_from_slice(b"\"}\n{\"kind\":\"claude\",\"at\":3}\n");
        fs::write(file_for(dir.path(), "w"), bytes)?;
        let mut ats = Vec::new();
        for_each(dir.path(), "w", 0.0, None, |last| ats.push(last.at));
        assert_eq!(ats, vec![Some(1.0), Some(2.0), Some(3.0)]);
        Ok(())
    }

    #[test]
    fn reads_known_kinds_after_since_and_skips_the_rest() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            file_for(dir.path(), "w"),
            "{\"kind\":\"claude\",\"at\":5,\"event\":\"Stop\"}\nnot json\n{\"kind\":\"mystery\",\"at\":9}\n{\"kind\":\"claude\",\"event\":\"Stop\"}\n{\"kind\":\"claude\",\"at\":1}\n\n",
        )?;
        let mut seen = Vec::new();
        for_each(dir.path(), "w", 2.0, None, |last| seen.push(last.at));
        assert_eq!(seen, vec![Some(5.0)]);
        assert_eq!(workspaces(dir.path()), vec!["w".to_owned()]);
        Ok(())
    }
}
