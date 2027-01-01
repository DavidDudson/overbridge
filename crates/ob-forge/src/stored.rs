//! Bundles on disk under `<meta>/pr-context`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::context::{CONTEXT_VERSION, PrContext};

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
    let pr_context: PrContext = serde_json::from_str(&text).ok()?;
    (pr_context.version == CONTEXT_VERSION && pr_context.slug == slug && pr_context.pr == pr)
        .then_some(pr_context)
}

/// The PR numbers of `slug` that have a stored bundle.
#[must_use]
pub fn list_stored(meta: &Path, slug: &str) -> Vec<u64> {
    let prefix = format!("{}-", slug.replacen('/', "-", 1));
    let Ok(dir) = fs::read_dir(context_dir(meta)) else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .filter_map(|err| {
            let name = err.file_name().into_string().ok()?;
            let number: u64 = name
                .strip_prefix(&prefix)?
                .strip_suffix(".json")?
                .parse()
                .ok()?;
            (number > 0 && read_stored(meta, slug, number).is_some()).then_some(number)
        })
        .collect()
}

/// Write `bundle` by rename, so a reader never sees half a file; only the owner reads it.
///
/// # Errors
/// The text of the I/O or encoding failure.
pub fn write_stored(meta: &Path, bundle: &PrContext) -> Result<(), String> {
    let file = context_dir(meta).join(bundle_file(&bundle.slug, bundle.pr));
    let text = serde_json::to_string(bundle).map_err(|err| err.to_string())?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    }
    ob_fs::write_atomic_mode(&file, format!("{text}\n").as_bytes(), 0o600)
        .map_err(|err| err.to_string())
}
