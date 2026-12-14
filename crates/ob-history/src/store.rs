//! The jsonl stores: one file per workspace, one record per line, read as a stream.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::hooks::Stages;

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
pub fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `<dir>/<ws>.jsonl`.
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
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|f| f.strip_suffix(".jsonl").map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// Calls `f` for each record of `ws` at or after `since` (epoch ms), oldest first. A missing file, a line that is not
/// JSON and a record with no numeric `at` or an unknown kind are skipped, as the TypeScript store does. A line that
/// does not contain `needle` is skipped unparsed: pass text every wanted record holds, such as `"claude"`.
pub fn for_each(
    dir: &Path,
    ws: &str,
    since: f64,
    needle: Option<&str>,
    mut f: impl FnMut(&Line<'_>),
) {
    let Ok(file) = File::open(file_for(dir, ws)) else {
        return;
    };
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut buf = String::new();

    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = buf.trim_end();
        if text.is_empty() || needle.is_some_and(|n| !text.contains(n)) {
            continue;
        }
        let Ok(line) = serde_json::from_str::<Line<'_>>(text) else {
            continue;
        };
        let known = line.kind.as_deref().is_some_and(|k| KINDS.contains(&k));
        if known && line.at.is_some_and(|at| at >= since) {
            f(&line);
        }
    }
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
    fn reads_known_kinds_after_since_and_skips_the_rest() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            file_for(dir.path(), "w"),
            "{\"kind\":\"claude\",\"at\":5,\"event\":\"Stop\"}\nnot json\n{\"kind\":\"mystery\",\"at\":9}\n{\"kind\":\"claude\",\"event\":\"Stop\"}\n{\"kind\":\"claude\",\"at\":1}\n\n",
        )?;
        let mut seen = Vec::new();
        for_each(dir.path(), "w", 2.0, None, |l| seen.push(l.at));
        assert_eq!(seen, vec![Some(5.0)]);
        assert_eq!(workspaces(dir.path()), vec!["w".to_owned()]);
        Ok(())
    }
}
