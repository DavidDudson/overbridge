//! Keeps the engine free of providers: who may depend on one, and how often one is still named.

use std::collections::BTreeMap;

use crate::Violation;
use crate::config::Arch;
use crate::rules::layers::{CrateInfo, dep_line};
use crate::source::File;

pub const DEP: &str = "provider-dep";
pub const RATCHET: &str = "provider-ratchet";

const PREFIX: &str = "ob-provider-";

/// Names short or common enough to count only as a whole word (`_` separates words).
const WHOLE_WORD: [&str; 2] = ["nx", "cargo"];

#[must_use]
pub fn is_engine(name: &str) -> bool {
    !name.starts_with(PREFIX) && name != "xtask"
}

/// An engine crate other than a root may not depend on an `ob-provider-*` crate.
#[must_use]
pub fn deps(
    crates: &[CrateInfo],
    config: &Arch,
    manifest_text: &BTreeMap<String, String>,
) -> Vec<Violation> {
    crates
        .iter()
        .filter(|krate| is_engine(&krate.name) && !config.providers.roots.contains(&krate.name))
        .flat_map(|krate| {
            krate
                .deps
                .iter()
                .filter(|dep| dep.starts_with(PREFIX))
                .map(|dep| {
                    let line = manifest_text
                        .get(&krate.name)
                        .map_or(1, |text| dep_line(text, dep));

                    Violation::new(
                        &krate.manifest,
                        line,
                        DEP,
                        format!(
                            "{} depends on {dep}; read the provider registry instead",
                            krate.name
                        ),
                    )
                })
        })
        .collect()
}

/// `line` without the names of linked provider crates.
fn unlinked(line: &str) -> String {
    line.split("ob_provider_")
        .enumerate()
        .map(|(index, part)| match index {
            0 => part,
            _ => part.trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || ch == '_'),
        })
        .collect()
}

/// Whether a word boundary lies before byte `at`: an edge, a separator or a camel-case hump.
fn boundary(line: &[u8], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|at| line.get(at));

    match (before, line.get(at)) {
        (Some(before), Some(after)) => {
            let joined = [before, after]
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric());
            let hump = before.is_ascii_lowercase() && after.is_ascii_uppercase();

            !joined || hump
        }
        _ => true,
    }
}

/// Case-insensitive mentions of `name`. Linked provider crates and Cargo's own `CARGO_*` variables are not mentions.
fn mentions(text: &str, name: &str) -> usize {
    let whole = WHOLE_WORD.contains(&name);

    text.lines()
        .map(unlinked)
        .map(|line| {
            line.to_ascii_lowercase()
                .match_indices(name)
                .filter(|(start, _)| {
                    let end = start.saturating_add(name.len());
                    let cargo_variable = line
                        .get(*start..)
                        .is_some_and(|rest| rest.starts_with("CARGO_"));
                    let word = boundary(line.as_bytes(), *start) && boundary(line.as_bytes(), end);

                    !cargo_variable && (!whole || word)
                })
                .count()
        })
        .sum()
}

/// Each name in `[provider-names]` must be mentioned exactly as often as recorded.
#[must_use]
pub fn ratchet(files: &[&File], config: &Arch) -> Vec<Violation> {
    config
        .provider_names
        .iter()
        .filter_map(|(name, &recorded)| {
            let found: usize = files.iter().map(|file| mentions(file.text(), name)).sum();
            let message = match found.cmp(&recorded) {
                std::cmp::Ordering::Equal => return None,
                std::cmp::Ordering::Greater => format!(
                    "engine sources name `{name}` {found} times, above {recorded}; move the provider code into an \
                     ob-provider-* crate"
                ),
                std::cmp::Ordering::Less => format!(
                    "engine sources name `{name}` {found} times, below {recorded}; lower [provider-names] {name} to \
                     {found}"
                ),
            };

            Some(Violation::new("arch/arch.toml", 1, RATCHET, message))
        })
        .collect()
}
