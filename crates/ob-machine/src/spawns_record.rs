//! The spawns series, `<meta>/usage-history/@spawns.jsonl`: obd writes what the kernel told it, and where the kernel
//! refuses, every overbridge process writes its own spawn sites.

use std::path::{Path, PathBuf};

use ob_meter::spawns::Key;
use serde::Serialize;

use crate::usage_record::{USAGE_MAX_BYTES, append, history_dir};

pub const SPAWNS_KEY: &str = "@spawns";

/// Present while the kernel's events are refused, so short-lived processes record their own spawns.
#[must_use]
pub fn fallback_marker(meta: &Path) -> PathBuf {
    meta.join("spawns-fallback")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Kernel,
    Sites,
}

#[derive(Serialize)]
struct Row<'a> {
    program: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    word: &'a str,
    caller: &'a str,
    bucket: &'static str,
    count: u64,
}

#[derive(Serialize)]
struct Line<'a> {
    kind: &'static str,
    at: u64,
    source: Source,
    #[serde(skip_serializing_if = "is_zero")]
    lost: u64,
    rows: Vec<Row<'a>>,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Appends one record; nothing when there is nothing to tell.
///
/// # Errors
///
/// Returns `Err` when the series cannot be written.
pub fn record(
    meta: &Path,
    at: u64,
    source: Source,
    lost: u64,
    counts: &[(Key, u64)],
) -> std::io::Result<()> {
    if counts.is_empty() && lost == 0 {
        return Ok(());
    }
    let rows = counts
        .iter()
        .map(|(key, count)| Row {
            program: &key.program,
            word: key.word,
            caller: &key.caller,
            bucket: key.bucket.name(),
            count: *count,
        })
        .collect();
    let line = Line {
        kind: "spawns",
        at,
        source,
        lost,
        rows,
    };
    let dir = history_dir(meta);
    std::fs::create_dir_all(&dir)?;
    // many processes write here, and a trim rewrites the file
    let lock = std::fs::File::create(dir.join("@spawns.lock"))?;
    lock.lock()?;
    append(&dir, SPAWNS_KEY, &line, USAGE_MAX_BYTES)
}

/// At the end of an overbridge process: its spawn sites, where the kernel's events are refused.
///
/// # Errors
///
/// Returns `Err` when the series cannot be written.
pub fn flush_sites(meta: &Path, at: u64) -> std::io::Result<()> {
    if !fallback_marker(meta).exists() {
        return Ok(());
    }
    record(meta, at, Source::Sites, 0, &ob_meter::spawns::drain_sites())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_meter::spawns::Bucket;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_record_is_one_line_without_empty_fields() {
        let meta = tempfile::tempdir().expect("tempdir");
        let key = Key {
            program: "git".to_owned(),
            word: "status",
            caller: "obd".to_owned(),
            bucket: Bucket::Overbridge,
        };

        record(meta.path(), 5, Source::Kernel, 0, &[(key, 2)]).expect("write");
        record(meta.path(), 6, Source::Kernel, 0, &[]).expect("write nothing");

        let text = std::fs::read_to_string(history_dir(meta.path()).join("@spawns.jsonl"));
        assert_eq!(
            text.expect("read"),
            "{\"kind\":\"spawns\",\"at\":5,\"source\":\"kernel\",\"rows\":[{\"program\":\"git\",\"word\":\"status\",\"caller\":\"obd\",\"bucket\":\"overbridge\",\"count\":2}]}\n"
        );
    }
}
