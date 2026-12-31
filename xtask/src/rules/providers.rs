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

/// Case-insensitive mentions of `name`. Lines that link a provider crate and Cargo's own `CARGO_*` variables are not
/// mentions.
fn mentions(text: &str, name: &str) -> usize {
    let whole = WHOLE_WORD.contains(&name);

    text.lines()
        .filter(|line| !line.contains("ob_provider_"))
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            let bytes = lower.as_bytes();
            let letter = |at: Option<usize>| {
                at.and_then(|at| bytes.get(at))
                    .is_some_and(u8::is_ascii_alphanumeric)
            };

            lower
                .match_indices(name)
                .filter(|(start, _)| {
                    let end = start.saturating_add(name.len());
                    let cargo_variable = line
                        .get(*start..)
                        .is_some_and(|rest| rest.starts_with("CARGO_"));

                    !cargo_variable
                        && !(whole && (letter(start.checked_sub(1)) || letter(Some(end))))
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
