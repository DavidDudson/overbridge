//! `ob-history perf`: compute every perf view and write `perf.json`, the Rust twin of `refreshPerf` (`src/perf-cache.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::deps::Deps;
use crate::error::HistoryError;
use crate::perf;

/// What the command was asked.
#[derive(Debug, Clone)]
pub struct Request {
    /// The meta directory holding `history`, `usage-history` and `engine-errors`.
    pub meta: PathBuf,
    /// The deps file the TypeScript side wrote.
    pub deps: PathBuf,
    /// Epoch ms the views are computed for.
    pub now_ms: f64,
    /// Where to write the views, by rename, mode 0600.
    pub out: PathBuf,
}

/// Write `bytes` to `path` by rename, so a reader never sees half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), HistoryError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|source| HistoryError::Io {
            action: "create",
            path: dir.to_path_buf(),
            source,
        })?;
    }
    ob_fs::write_atomic_mode(path, bytes, 0o600).map_err(|source| HistoryError::Write {
        path: path.to_path_buf(),
        source: Box::new(source),
    })
}

/// Compute the views and write them; the file is what `JSON.stringify(views)` gives.
///
/// # Errors
/// The deps file is unreadable or not the deps shape, or the output cannot be written.
pub fn run(req: &Request) -> Result<(), HistoryError> {
    let text = fs::read_to_string(&req.deps).map_err(|source| HistoryError::Io {
        action: "read",
        path: req.deps.clone(),
        source,
    })?;
    let deps: Deps = serde_json::from_str(&text).map_err(|source| HistoryError::Parse {
        path: req.deps.clone(),
        source,
    })?;
    let views = perf::compute(&req.meta, &deps, req.now_ms)?;
    write_atomic(&req.out, serde_json::to_string(&views)?.as_bytes())
}
