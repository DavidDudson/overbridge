//! The new-internal-errors footer hint, shown until the errors view is opened.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ob_history::record::Record;
use ob_history::store::{file_for, read_records};

/// Key in `<meta>/engine-errors`.
const ENGINE_KEY: &str = "@engine";
/// Older errors never raise the hint.
const HINT_MAX_AGE_MS: f64 = 24.0 * 3_600_000.0;

/// Epoch milliseconds.
type Clock<'a> = dyn Fn() -> f64 + 'a;

/// The two files' times and the resulting hint.
#[derive(Debug)]
struct Seen {
    errors: Option<SystemTime>,
    marked: Option<SystemTime>,
    hint: Option<String>,
}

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

/// Re-reads the engine-error file only when it or the errors view stamp changed.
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
    #[must_use]
    pub fn new(meta: &Path, now_ms: Box<Clock<'a>>) -> Self {
        Self {
            meta: meta.to_path_buf(),
            now_ms,
            last: None,
        }
    }

    /// Counts errors from the last day recorded after the last look.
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
