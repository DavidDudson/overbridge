//! Rejects the open proposals that can no longer be applied.

use std::path::Path;

use ob_fs::{f64_from_i64, is_read_only};
use ob_shellview::Vocabulary;

use crate::cache::PatchCache;
use crate::decide::lock;
use crate::patch::{try_patch, validate};
use crate::store::{Proposal, Status, list, read, read_config, write};

const REASON: &str = "no longer applicable";

/// A proposal this pass rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expired {
    pub id: String,
    pub ws: String,
    /// The root `config.yml` cannot be written, so a new proposal would be refused.
    pub read_only: bool,
}

/// Rejects what can no longer be applied.
///
/// That is every open proposal of a read-only config, else each whose patch git refuses, changes
/// nothing or makes an invalid config. A git that did not finish, or a config that is itself unreadable or
/// invalid, says nothing about a patch.
#[must_use]
pub fn expire(
    meta: &Path,
    config_file: &Path,
    cache: &PatchCache,
    vocabulary: Vocabulary,
    now_ms: i64,
) -> Vec<Expired> {
    let open: Vec<Proposal> = list(meta)
        .into_iter()
        .filter(|found| found.status.is_open())
        .collect();

    if open.is_empty() {
        return Vec::new();
    }
    let read_only = is_read_only(config_file);
    let Ok(current) = read_config(config_file) else {
        return Vec::new();
    };

    if !read_only && validate(&current, vocabulary).is_err() {
        return Vec::new();
    }
    let stale: Vec<Proposal> = open
        .into_iter()
        .filter(|found| {
            read_only
                || found.patch.as_deref().is_some_and(|patch| {
                    cache
                        .outcome(&current, patch, |current, patch| {
                            try_patch(current, patch, vocabulary)
                        })
                        .is_err_and(|failure| !failure.unfinished)
                })
        })
        .collect();

    if stale.is_empty() {
        return Vec::new();
    }
    let Ok(_held) = lock(meta) else {
        return Vec::new();
    };

    // judged against a config that has since changed: the next pass looks again
    if read_config(config_file).ok().as_ref() != Some(&current) {
        return Vec::new();
    }

    stale
        .into_iter()
        .filter_map(|found| {
            let latest = read(meta, &found.id)
                .filter(|now| now.status.is_open() && now.patch == found.patch)?;

            write(
                meta,
                &Proposal {
                    status: Status::Rejected,
                    decided_at: Some(f64_from_i64(now_ms)),
                    reason: Some(REASON.to_owned()),
                    ..latest
                },
            )
            .ok()?;

            Some(Expired {
                id: found.id,
                ws: found.ws,
                read_only,
            })
        })
        .collect()
}
