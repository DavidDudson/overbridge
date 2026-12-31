//! The cut an append-only log takes past its size limit, and the marker it leaves beside the log, so a reader
//! can tell what it no longer holds.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What every cut of one log has dropped, by the times of the dropped lines in epoch ms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trimmed {
    /// The oldest dropped line.
    pub from: f64,
    /// The newest dropped line.
    pub to: f64,
    /// The newest dropped line of each workspace a dropped line names, for a log they share.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ws: BTreeMap<String, f64>,
}

/// A history record is stamped `at`, a CI job `endedMs`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stamped {
    at: Option<f64>,
    ended_ms: Option<f64>,
    ws: Option<String>,
}

impl Trimmed {
    fn of(line: &str) -> Option<Self> {
        let found: Stamped = serde_json::from_str(line).ok()?;
        let at = found.at.or(found.ended_ms)?;

        Some(Self {
            from: at,
            to: at,
            ws: found.ws.map(|ws| (ws, at)).into_iter().collect(),
        })
    }

    fn joined(self, other: Self) -> Self {
        let ws = other.ws.into_iter().fold(self.ws, |mut held, (ws, at)| {
            let newest = held.entry(ws).or_insert(at);
            *newest = newest.max(at);
            held
        });

        Self {
            from: self.from.min(other.from),
            to: self.to.max(other.to),
            ws,
        }
    }
}

fn marker(log: &Path) -> PathBuf {
    let mut name = OsString::from(log);
    name.push(".trimmed");
    name.into()
}

/// What was cut from `log`; none when nothing was, or its marker cannot be read.
#[must_use]
pub fn trimmed(log: &Path) -> Option<Trimmed> {
    serde_json::from_slice(&std::fs::read(marker(log)).ok()?).ok()
}

/// Cuts `log` to the newest half of its lines and notes what was dropped. The marker is written first, so a failure
/// never leaves a cut log unmarked.
///
/// # Errors
/// When the log cannot be read, or it or its marker cannot be written. The log is then left whole.
pub fn cut_to_newest_half(log: &Path) -> std::io::Result<()> {
    let text = std::fs::read_to_string(log)?;
    let lines: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
    let (dropped, kept) = lines.split_at(lines.len() / 2);
    let held = dropped
        .iter()
        .filter_map(|line| Trimmed::of(line))
        .chain(trimmed(log))
        .reduce(Trimmed::joined);

    if let Some(held) = held {
        let body = serde_json::to_vec(&held)?;
        crate::write_atomic_mode(&marker(log), &body, 0o600).map_err(std::io::Error::other)?;
    }

    crate::write_atomic_mode(log, format!("{}\n", kept.join("\n")).as_bytes(), 0o600)
        .map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn each_cut_widens_what_the_marker_says_was_dropped() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("jobs.jsonl");
        std::fs::write(
            &log,
            concat!(
                r#"{"at":10}"#,
                "\n",
                r#"{"endedMs":30,"ws":"a"}"#,
                "\n",
                r#"{"endedMs":40,"ws":"a"}"#,
                "\n",
                r#"{"endedMs":50,"ws":"b"}"#,
                "\n",
            ),
        )?;
        assert_eq!(trimmed(&log), None);

        cut_to_newest_half(&log)?;
        cut_to_newest_half(&log)?;

        assert_eq!(
            std::fs::read_to_string(&log)?,
            concat!(r#"{"endedMs":50,"ws":"b"}"#, "\n")
        );
        assert_eq!(
            trimmed(&log),
            Some(Trimmed {
                from: 10.0,
                to: 40.0,
                ws: [("a".to_owned(), 40.0)].into(),
            })
        );
        Ok(())
    }
}
