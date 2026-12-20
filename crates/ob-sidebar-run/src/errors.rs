//! The hint that new internal errors appeared (`createErrorHintReader` of `src/error-hint.ts`): shown in the footer until the errors view has been looked at.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ob_history::record::Record;
use ob_history::store::{file_for, read_records};

/// The engine errors' key in `<meta>/engine-errors`.
const ENGINE_KEY: &str = "@engine";
/// Errors older than this never raise the hint, seen or not.
const HINT_MAX_AGE_MS: f64 = 24.0 * 3_600_000.0;

/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;

/// What the last read saw: the two files' times, and the hint they gave.
#[derive(Debug)]
struct Seen {
    errors: Option<SystemTime>,
    marked: Option<SystemTime>,
    hint: Option<String>,
}

/// The hint text for `count` unseen errors; none for none.
fn hint_text(count: f64) -> Option<String> {
    (count > 0.0).then(|| {
        let plural = if (count - 1.0).abs() < f64::EPSILON { "" } else { "s" };

        format!("{count} new internal error{plural}: overbridge history --by errors, or the Stats errors view")
    })
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Reads the engine-error file only when it, or the stamp of the errors view, changed.
pub struct ErrorHint<'a> {
    meta: PathBuf,
    now_ms: Box<Clock<'a>>,
    last: Option<Seen>,
}

impl std::fmt::Debug for ErrorHint<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("ErrorHint")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

impl<'a> ErrorHint<'a> {
    /// The hint over the errors in `meta`.
    #[must_use]
    pub fn new(meta: &Path, now_ms: Box<Clock<'a>>) -> Self {
        Self {
            meta: meta.to_path_buf(),
            now_ms,
            last: None,
        }
    }

    /// The hint for the errors recorded after the last look and in the last day; none when there are none.
    pub fn read(&mut self) -> Option<String> {
        let folder = self.meta.join("engine-errors");
        let errors = modified(&file_for(&folder, ENGINE_KEY));

        errors?;

        let marked = modified(&self.meta.join("engine-errors.seen"));

        if let Some(last) = &self.last
            && last.errors == errors
            && last.marked == marked
        {
            return last.hint.clone();
        }

        let now = (self.now_ms)();
        let seen = std::fs::read_to_string(self.meta.join("engine-errors.seen"))
            .ok()
            .and_then(|text| text.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let since = seen.max(now - HINT_MAX_AGE_MS);
        let count: f64 = read_records(&folder, ENGINE_KEY, since)
            .iter()
            .filter_map(|record| {
                if let Record::EngineError(row) = record {
                    Some(row)
                } else {
                    None
                }
            })
            .filter(|row| row.at > since)
            .map(|row| row.count)
            .sum();
        let hint = hint_text(count);

        self.last = Some(Seen {
            errors,
            marked,
            hint: hint.clone(),
        });

        hint
    }
}
