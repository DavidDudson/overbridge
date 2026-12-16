//! `ob-history perf`: compute every perf view and write `perf.json`, the Rust twin of `refreshPerf` (`src/perf-cache.ts`).

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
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
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("open {}", tmp.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("write {}", tmp.display()))?;
    file.sync_all()
        .with_context(|| format!("sync {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("rename to {}", path.display()))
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
