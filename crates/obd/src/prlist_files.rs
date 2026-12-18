//! What the PR list route reads besides GitHub.
//!
//! The webhook hints, the repo registry and a repo's CI gate pattern, shared with the
//! native CLI through `ob-prlist`. Here the gate pattern is compiled with the `regex` crate.

use std::path::Path;

use ob_config::RootLayers;
use regex::{Regex, RegexBuilder};

pub(crate) use ob_prlist::drop_hints;

/// Take the hints the webhook receiver appended and count the young ones, those left from an earlier take included.
#[must_use]
pub(crate) fn take_hints(meta: &Path, now: u64) -> usize {
    ob_prlist::take_hints(meta, now)
}

/// The gate pattern of a repo slug, looked up once per slug.
pub(crate) fn gate_lookup<'a>(
    layers: &'a RootLayers,
    root: &Path,
) -> impl Fn(&str) -> Option<Regex> + 'a {
    ob_config::gate_lookup(layers, root, |pattern| {
        RegexBuilder::new(pattern)
            .case_insensitive(true)
            .build()
            .ok()
    })
}
