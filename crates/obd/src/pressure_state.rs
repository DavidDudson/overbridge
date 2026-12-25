use std::fs;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, StateLock, SystemPace};
use ob_history::num::js_number;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::reclaim;
use crate::usage_record::{MachineRaw, MachineSample};

/// A workspace tree the loop stopped with SIGSTOP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sleeper {
    pub ws: String,
    /// Every pid stopped (a check's wrapper first).
    #[serde(default)]
    pub pids: Vec<u32>,
    #[serde(default)]
    pub label: String,
    /// Epoch ms it was stopped.
    #[serde(default, serialize_with = "js_number")]
    pub since: f64,
}

/// A workspace the loop paused (iceboxed with reason `paused`); only these are thawed when the machine is calm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Paused {
    pub ws: String,
    /// Epoch ms it was paused.
    #[serde(default, serialize_with = "js_number")]
    pub since: f64,
    /// It was paused for being idle, not for a heavy tree: it is removed after `pause-die-seconds` and has no cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<bool>,
}

/// The loop's counters and what it holds stopped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PressureState {
    #[serde(serialize_with = "js_number")]
    pub at: f64,
    /// Passes in a row over a limit, and passes in a row calm.
    pub hot: u32,
    pub clear: u32,
    /// The highest rung reached in this episode: 0 none, 1 deprioritised, 2 stopped, 3 killed.
    pub level: u32,
    /// Epoch ms of the last step up the ladder.
    #[serde(serialize_with = "js_number")]
    pub acted_at: f64,
    /// Workspaces whose build trees were reniced in this episode, so each is niced once.
    pub deprioritised: Vec<String>,
    pub asleep: Vec<Sleeper>,
    pub paused: Vec<Paused>,
    /// Workspaces a pause was refused for in this episode; cleared when calm.
    pub pause_failed: Vec<String>,
    /// The read the next sample's rates are measured against.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<MachineRaw>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<MachineSample>,
    pub reasons: Vec<String>,
}

impl PressureState {
    pub fn take_measured(&mut self, held: &Self) {
        self.at = held.at;
        self.prev.clone_from(&held.prev);
        self.last.clone_from(&held.last);
        self.reasons.clone_from(&held.reasons);
    }
}

#[must_use]
pub fn legacy_pressure_path(meta: &Path) -> PathBuf {
    meta.join("pressure.json")
}

/// `<meta>/reclaim.json`.
#[must_use]
pub fn reclaim_path(meta: &Path) -> PathBuf {
    meta.join("reclaim.json")
}

pub(crate) fn read_doc(meta: &Path) -> Map<String, Value> {
    fs::read_to_string(reclaim_path(meta))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(crate) fn patch_doc(
    meta: &Path,
    change: impl FnOnce(&mut Map<String, Value>),
) -> std::io::Result<()> {
    let _lock = StateLock::acquire(
        &meta.join("reclaim.lock"),
        LockPolicy::default(),
        &SystemPace,
    )
    .map_err(std::io::Error::other)?;
    let mut doc = match fs::read_to_string(reclaim_path(meta)) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(err) => return Err(err),
    };

    change(&mut doc);
    write_atomic(&reclaim_path(meta), &serde_json::to_string(&doc)?)
}

/// Parse the file; a missing or malformed one is an empty state, so nothing stays asleep because of a bad file.
#[must_use]
pub fn parse(text: &str) -> PressureState {
    let mut state: PressureState = serde_json::from_str(text).unwrap_or_default();
    // a pid of 0 or 1 would signal a process group or init
    for stream in &mut state.asleep {
        stream.pids.retain(|item| *item > 1);
    }
    state
}

#[must_use]
pub fn read_pressure(meta: &Path) -> PressureState {
    read_doc(meta).get("pressure").map_or_else(
        || {
            fs::read_to_string(legacy_pressure_path(meta))
                .map_or_else(|_| PressureState::default(), |text| parse(&text))
        },
        |held| parse(&held.to_string()),
    )
}

fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    ob_fs::write_atomic(file, text.as_bytes()).map_err(Into::into)
}

/// Write the machine-pressure state to `reclaim.json`.
///
/// # Errors
///
/// Returns `Err` when the state cannot be serialised or written.
pub fn write_pressure(meta: &Path, state: &PressureState) -> std::io::Result<()> {
    let mut held = serde_json::to_value(state)?;

    if let Some(fields) = held.as_object_mut() {
        for measured in ["at", "prev", "last", "reasons"] {
            fields.remove(measured);
        }
    }
    patch_doc(meta, |doc| {
        doc.insert("pressure".to_owned(), held);
    })?;
    match fs::remove_file(legacy_pressure_path(meta)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// The reclaimer's streaks; a missing or malformed file is an empty state.
#[must_use]
pub fn read_reclaim(meta: &Path) -> reclaim::State {
    serde_json::from_value(Value::Object(read_doc(meta))).unwrap_or_default()
}

/// Write the reclaimer state to `reclaim.json`.
///
/// # Errors
///
/// Returns `Err` when the state cannot be serialised or written.
pub fn write_reclaim(meta: &Path, state: &reclaim::State) -> std::io::Result<()> {
    let Value::Object(fields) = serde_json::to_value(state)? else {
        return Err(std::io::Error::other("the reclaim state is not a mapping"));
    };

    patch_doc(meta, |doc| doc.extend(fields))
}

/// SIGCONT every recorded sleeper and forget them: obd's exit, a disabled loop. Returns the workspaces resumed.
///
/// # Errors
///
/// Returns `Err` when the cleared state cannot be written.
pub fn resume_all(meta: &Path, cont: &dyn Fn(u32)) -> std::io::Result<Vec<String>> {
    let state = read_pressure(meta);
    state
        .asleep
        .iter()
        .flat_map(|text| text.pids.iter().copied())
        .for_each(cont);
    if !state.asleep.is_empty() || !state.deprioritised.is_empty() {
        let kept = PressureState {
            asleep: Vec::new(),
            deprioritised: Vec::new(),
            level: 0,
            hot: 0,
            clear: 0,
            ..state.clone()
        };
        write_pressure(meta, &kept)?;
    }
    Ok(state.asleep.into_iter().map(|text| text.ws).collect())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "a failing setup should panic with its message"
    )]

    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_document_that_cannot_be_read_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = reclaim_path(dir.path());
        fs::write(&path, [0xff, 0xfe]).unwrap();

        let patched = patch_doc(dir.path(), |doc| {
            doc.insert("background".to_owned(), Value::Null);
        });

        assert!(patched.is_err());
        assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe]);
    }

    #[test]
    fn a_sleeper_in_the_old_file_moves_into_the_reclaim_state() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path();
        fs::write(
            legacy_pressure_path(meta),
            r#"{"level":2,"asleep":[{"ws":"w1","pids":[5]}],"reasons":["cpu"]}"#,
        )
        .unwrap();

        write_pressure(meta, &read_pressure(meta)).unwrap();
        let kept = read_pressure(meta);

        assert_eq!(
            (
                kept.level,
                kept.asleep.first().map(|each| each.pids.clone()),
                kept.reasons,
                legacy_pressure_path(meta).exists(),
            ),
            (2, Some(vec![5]), Vec::new(), false)
        );
    }
}
