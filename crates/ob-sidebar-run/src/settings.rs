//! The `[sidebar]` table of `repos.toml` as the pane reads it once at start (`sidebarMotion` of `src/config.ts`).

use ob_sidebar::{Motion, Pace};

const BAD_MOTION: &str = "repos.toml: sidebar.motion must be one of \"off\", \"while-active\"";
const BAD_FRAME: &str =
    "repos.toml: sidebar.frame-ms must be a whole number of milliseconds above 0";

/// `[sidebar] motion` and `frame-ms` of the `repos.toml` in `text`, and why a value was not taken.
///
/// A bad value must not end the pane: it runs still. A file that is missing or does not parse gives the defaults, as the layout
/// setting does.
#[must_use]
pub fn pace_of(text: Option<&str>) -> (Pace, Option<String>) {
    let table = text
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|table| {
            table
                .get("sidebar")
                .and_then(toml::Value::as_table)
                .cloned()
        })
        .unwrap_or_default();
    let mut pace = Pace::default();
    let mut fault = None;

    if let Some(value) = table.get("motion") {
        if let Some(motion) = value.as_str().and_then(Motion::parse) {
            pace.motion = motion;
        } else {
            pace.motion = Motion::Off;
            fault = Some(BAD_MOTION.to_owned());
        }
    }

    if let Some(value) = table.get("frame-ms") {
        let ms = value
            .as_integer()
            .and_then(|ms| u32::try_from(ms).ok())
            .filter(|ms| *ms > 0);

        if let Some(ms) = ms {
            pace.frame_ms = f64::from(ms);
        } else {
            fault = Some(fault.map_or_else(
                || BAD_FRAME.to_owned(),
                |motion| format!("{motion}; {BAD_FRAME}"),
            ));
        }
    }

    (pace, fault)
}
