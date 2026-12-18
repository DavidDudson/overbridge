//! The jsonl stores: one file per workspace, one record per line, read as a stream.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, ErrorKind};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::hooks::Stages;
use crate::record::Record;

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

/// Record kinds the TypeScript store keeps; a line of any other kind is dropped on read.
const KINDS: [&str; 18] = [
    "usage-sample",
    "machine-sample",
    "limit-sample",
    "claude",
    "check",
    "usage",
    "context",
    "subagent",
    "review",
    "review-outcome",
    "stage",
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

/// Calls `f` for each record of `ws` at or after `since` (epoch ms), oldest first.
///
/// A missing file, a line that is not
/// JSON and a record with no numeric `at` or an unknown kind are skipped, as the TypeScript store does. A line that
/// does not contain `needle` is skipped unparsed: pass text every wanted record holds, such as `"claude"`.
pub fn for_each(
    dir: &Path,
    ws: &str,
    since: f64,
    needle: Option<&str>,
    mut func: impl FnMut(&Line<'_>),
) {
    let Ok(file) = File::open(file_for(dir, ws)) else {
        return;
    };
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut buf = Vec::new();

    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        // invalid UTF-8 becomes U+FFFD, as Node decodes it, so one torn line costs one record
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

/// Every record of `ws` at or after `since`, in file order, as the TypeScript store reads them: a line that is not JSON, has no numeric
/// `at` or is of an unknown kind is dropped.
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
