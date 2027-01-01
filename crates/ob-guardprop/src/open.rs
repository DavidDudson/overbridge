//! The open proposals as a frontend shows them, each with the digest its decision is bound to.

use ob_shellview::Vocabulary;
use std::path::Path;

use ob_fs::{is_read_only, u64_from_f64};

use crate::cache::PatchCache;
use crate::decide::digest_of;
use crate::patch::try_patch;
use crate::store::{list, read_config};
use crate::view::plain_text;

/// One open proposal. `ws`, `why`, `diff` and `blocked` are escaped for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub id: String,
    pub ws: String,
    pub why: String,
    pub created_at: u64,
    /// Empty when there is no patch or it no longer applies.
    pub diff: String,
    /// Of the diff `apply-shown` and `reject-shown` compute.
    pub digest: String,
    /// Why it can only be rejected.
    pub blocked: Option<String>,
}

/// The diff to show and digest, or why there is none to apply.
fn judged(
    config_file: &Path,
    patch: Option<&str>,
    cache: &PatchCache,
    vocabulary: Vocabulary,
) -> (String, Option<String>) {
    let Some(patch) = patch else {
        return (
            String::new(),
            Some("no patch yet: an admin workspace drafts it".to_owned()),
        );
    };
    let current = match read_config(config_file) {
        Ok(current) => current,
        Err(failure) => return (String::new(), Some(failure.text)),
    };

    match cache.outcome(&current, patch, |current, patch| {
        try_patch(current, patch, vocabulary)
    }) {
        Ok(applied) => {
            let read_only = is_read_only(config_file).then(|| {
                "the root config.yml is read-only: make this change in the source that generates it, then reject"
                    .to_owned()
            });

            (applied.diff, read_only)
        }
        Err(reason) => (
            format!("(this patch no longer applies: {})", reason.text),
            Some("the patch no longer applies".to_owned()),
        ),
    }
}

/// Oldest first.
#[must_use]
pub fn open(
    meta: &Path,
    config_file: &Path,
    cache: &PatchCache,
    vocabulary: Vocabulary,
) -> Vec<Open> {
    let found: Vec<_> = list(meta)
        .into_iter()
        .filter(|found| found.status.is_open())
        .collect();
    let patches: Vec<&str> = found
        .iter()
        .filter_map(|found| found.patch.as_deref())
        .collect();

    cache.keep_only(&patches);
    found
        .into_iter()
        .map(|found| {
            let (diff, blocked) = judged(config_file, found.patch.as_deref(), cache, vocabulary);

            Open {
                digest: digest_of(&diff),
                id: found.id,
                ws: plain_text(&found.ws),
                why: plain_text(&found.why),
                created_at: u64_from_f64(found.created_at),
                diff: plain_text(&diff),
                blocked: blocked.map(|text| plain_text(&text)),
            }
        })
        .collect()
}
