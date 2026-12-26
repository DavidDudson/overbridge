//! What obd's reaper left for the sidebars; a pane only reads it.

use serde_json::Value;

use crate::reap::Reaped;

/// Older marks are hidden: the keep tick that writes them has stopped.
const MAX_AGE_MS: f64 = 60_000.0;

#[must_use]
pub fn read_reap_marks(view: Option<&Value>, now_ms: f64) -> Reaped {
    view.and_then(|view| marks(view.get("reap")?, now_ms))
        .unwrap_or_default()
}

fn marks(raw: &Value, now_ms: f64) -> Option<Reaped> {
    let wrote = raw.get("at")?.as_f64()?;

    if now_ms - wrote > MAX_AGE_MS {
        return None;
    }

    let unsaved = raw.get("unsaved")?.as_array()?;
    let faults = raw.get("faults")?.as_object()?;

    Some(Reaped {
        unsaved: unsaved
            .iter()
            .filter_map(|name| name.as_str().map(str::to_owned))
            .collect(),
        faults: faults
            .iter()
            .filter_map(|(ws, why)| why.as_str().map(|text| (ws.clone(), text.to_owned())))
            .collect(),
    })
}
