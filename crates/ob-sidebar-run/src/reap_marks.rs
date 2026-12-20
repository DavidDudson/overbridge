//! What obd's reaper left for the sidebars (`readReapMarks` of `src/auto-remove.ts`): the reaper runs in the server, a pane only reads this.

use std::path::Path;

use ob_sidebar::Reaped;
use serde_json::Value;

/// Marks older than this are not shown: the keep tick that wrote them has stopped.
const MAX_AGE_MS: f64 = 60_000.0;

/// The marks `<meta>/reap.json` holds, or none when there are none, they are unreadable or older than a minute.
#[must_use]
pub fn read_reap_marks(meta: &Path, now_ms: f64) -> Reaped {
    marks(meta, now_ms).unwrap_or_default()
}

fn marks(meta: &Path, now_ms: f64) -> Option<Reaped> {
    let raw: Value = serde_json::from_slice(&std::fs::read(meta.join("reap.json")).ok()?).ok()?;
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
