//! `<meta>/planning/<ws>.json`: whether a workspace's run is still planning, and the effort its last planning
//! launch chose.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The choice one planning launch made. Every field is unset for a run that is marked and not yet launched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planning {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Why that effort.
    pub reason: Option<String>,
    /// The run moved past planning. The choice stays: it is what the running session started on.
    pub done: bool,
}

fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("planning").join(format!("{ws}.json"))
}

/// None for a workspace with no record, or one that does not read.
#[must_use]
pub fn read(meta: &Path, ws: &str) -> Option<Planning> {
    let text = std::fs::read_to_string(path(meta, ws)).ok()?;
    let raw: Value = serde_json::from_str(&text).ok()?;
    let field = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_owned);

    Some(Planning {
        model: field("model"),
        effort: field("effort"),
        reason: field("reason"),
        done: raw.get("done").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// # Errors
/// The record cannot be written.
pub fn write(meta: &Path, ws: &str, planning: &Planning) -> std::io::Result<()> {
    let path = path(meta, ws);
    let text = json!({
        "model": planning.model,
        "effort": planning.effort,
        "reason": planning.reason,
        "done": planning.done,
    });

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::write_atomic(&path, format!("{text:#}\n").as_bytes()).map_err(Into::into)
}

/// Best effort: a record left behind only shows or repeats an old choice.
pub fn clear(meta: &Path, ws: &str) {
    drop(std::fs::remove_file(path(meta, ws)));
}

/// Mark the run as past planning; nothing for a workspace with no record.
///
/// # Errors
/// The record cannot be written.
pub fn end(meta: &Path, ws: &str) -> std::io::Result<()> {
    match read(meta, ws) {
        Some(held) if !held.done => write(meta, ws, &Planning { done: true, ..held }),
        _ => Ok(()),
    }
}

/// Whether a launch now is a planning run: the phase says so, or there is none yet and the run was marked.
#[must_use]
pub fn applies(meta: &Path, ws: &str) -> bool {
    let phase = std::fs::read_to_string(meta.join("phase").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| raw.get("phase")?.as_str().map(str::to_owned));

    phase.map_or_else(
        || read(meta, ws).is_some_and(|held| !held.done),
        |phase| phase == "plan",
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Planning, applies, end, read, write};

    #[test]
    fn a_marked_run_plans_until_its_phase_moves_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = dir.path();
        let phase = |name: &str| {
            std::fs::create_dir_all(meta.join("phase")).expect("phase folder");
            std::fs::write(
                meta.join("phase/w.json"),
                format!(r#"{{"phase":"{name}"}}"#),
            )
            .expect("phase");
        };

        assert!(!applies(meta, "w"), "unmarked");
        write(meta, "w", &Planning::default()).expect("mark");
        assert!(applies(meta, "w"), "marked");
        phase("implement");
        assert!(!applies(meta, "w"), "implementing");
        end(meta, "w").expect("end");
        std::fs::remove_file(meta.join("phase/w.json")).expect("clear phase");
        assert!(!applies(meta, "w"), "ended");
        assert_eq!(read(meta, "w").map(|held| held.done), Some(true));
        phase("plan");
        assert!(applies(meta, "w"), "planning the next item");
    }
}
