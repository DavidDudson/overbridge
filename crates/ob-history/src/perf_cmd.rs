//! `ob-history perf`: compute every perf view and write `perf.json`, the Rust twin of `refreshPerf` (`src/perf-cache.ts`).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::deps::Deps;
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
fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    ob_fs::write_atomic_mode(path, bytes, 0o600)
        .with_context(|| format!("write {}", path.display()))
}

/// Compute the views and write them; the file is what `JSON.stringify(views)` gives.
///
/// # Errors
/// The deps file is unreadable or not the deps shape, or the output cannot be written.
pub fn run(req: &Request) -> anyhow::Result<()> {
    let text =
        fs::read_to_string(&req.deps).with_context(|| format!("read {}", req.deps.display()))?;
    let deps: Deps =
        serde_json::from_str(&text).with_context(|| format!("parse {}", req.deps.display()))?;
    let views = perf::compute(&req.meta, &deps, req.now_ms)?;
    write_atomic(&req.out, serde_json::to_string(&views)?.as_bytes())
}
