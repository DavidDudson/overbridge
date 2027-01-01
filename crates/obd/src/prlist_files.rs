//! What the PR list route reads besides GitHub.
//!
//! The webhook hints, the repo registry and a repo's CI gate pattern, shared with the
//! native CLI through `ob-prlist`. Both compile a gate pattern with `regress`.

use std::path::Path;

use ob_config::RootLayers;
use regress::Regex;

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
        Regex::with_flags(pattern, ob_config::gate_flags(pattern)).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gate_matches_as_the_cli_matches_it() {
        let root = tempfile::tempdir().unwrap();
        let yaml = ob_config::parse_yaml(
            "owners:\n  acme:\n    ci:\n      gates: ['^build \\d$', '^\\p{L}+ bot$']\n",
            "config.yml",
        )
        .unwrap();
        let layers = ob_config::root_layers_from(
            Some(&yaml),
            "config.yml",
            crate::providers::PROVIDERS.vocabulary(),
        )
        .unwrap();
        let gate = gate_lookup(&layers, root.path())("acme/widget").unwrap();
        let hit = |check: &str| gate.find(check).is_some();

        assert!(hit("Build 3"));
        assert!(hit("Policy bot"));
        assert!(!hit("build \u{663}"));
    }
}
