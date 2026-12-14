//! Bundles on disk under `<meta>/pr-context` (ports of the file half of `src/pr-context-run.ts`). The files are shared with the
//! TypeScript server, so the name, layout and mode are the same: what one builds the other serves next.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::bulk::Held;
use crate::context::{CONTEXT_VERSION, ContextProbe, PrContext};

/// Where the bundles are kept.
#[must_use]
pub fn context_dir(meta: &Path) -> PathBuf {
    meta.join("pr-context")
}

/// The file name of a bundle.
#[must_use]
pub fn bundle_file(slug: &str, pr: u64) -> String {
    format!("{}-{pr}.json", slug.replacen('/', "-", 1))
}

/// A stored bundle of `slug#pr`; a file of another PR (two repos can share a name prefix) or another shape reads as none.
#[must_use]
pub fn read_stored(meta: &Path, slug: &str, pr: u64) -> Option<PrContext> {
    let text = fs::read_to_string(context_dir(meta).join(bundle_file(slug, pr))).ok()?;
    let b: PrContext = serde_json::from_str(&text).ok()?;
    (b.v == CONTEXT_VERSION && b.slug == slug && b.pr == pr).then_some(b)
}

/// The PR numbers of `slug` that have a stored bundle.
#[must_use]
pub fn list_stored(meta: &Path, slug: &str) -> Vec<u64> {
    let prefix = format!("{}-", slug.replacen('/', "-", 1));
    let Ok(dir) = fs::read_dir(context_dir(meta)) else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n: u64 = name
                .strip_prefix(&prefix)?
                .strip_suffix(".json")?
                .parse()
                .ok()?;
            (n > 0 && read_stored(meta, slug, n).is_some()).then_some(n)
        })
        .collect()
}

/// Write `bundle` by rename, so a reader never sees half a file. Only the owner reads it.
///
/// # Errors
/// The text of the I/O or encoding failure.
pub fn write_stored(meta: &Path, bundle: &PrContext) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let dir = context_dir(meta);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(bundle_file(&bundle.slug, bundle.pr));
    let tmp = dir.join(format!(
        "{}.{}.tmp",
        bundle_file(&bundle.slug, bundle.pr),
        std::process::id()
    ));
    let text = serde_json::to_string(bundle).map_err(|e| e.to_string())?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes())
        .and_then(|()| f.write_all(b"\n"))
        .map_err(|e| e.to_string())?;
    fs::rename(&tmp, &file).map_err(|e| e.to_string())
}

/// What the item store knows of a PR, as the freshness rule reads it.
#[must_use]
pub fn probe_of(held: &Held) -> Option<ContextProbe> {
    let item = held.item.as_ref()?;
    Some(ContextProbe {
        at: Some(held.at),
        immutable: item.state == "MERGED" || item.state == "CLOSED",
        head_sha: item.head_sha.clone(),
        updated_at: item.updated_at.clone(),
        checks: item.checks.clone(),
        merge_state_status: item.merge_state_status.clone(),
    })
}
