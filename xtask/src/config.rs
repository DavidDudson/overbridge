//! The data the rules compare the code against: `arch/arch.toml`, `arch/expect-budget.toml` and `arch/error-budget.toml`.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::XtaskError;

/// `arch/arch.toml`: the layer map and which crates are core.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ArchConfig {
    /// Layer number per workspace crate; a crate may depend only on strictly lower layers.
    pub layers: BTreeMap<String, u8>,
    /// The functional-core crates, which get the strict rules.
    pub core: CoreConfig,
    /// Per-trait ceilings (`crate::Trait = n`) for traits that already have more than five required
    /// methods. A ceiling may shrink; a trait without an entry may have five.
    #[serde(default, rename = "trait-size")]
    pub trait_size: BTreeMap<String, usize>,
}

/// The `[core]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CoreConfig {
    /// Crate names.
    pub crates: BTreeSet<String>,
    /// Core crates at the edge (wire types) where raw primitives in public signatures are allowed.
    #[serde(default, rename = "raw-ok")]
    pub raw_ok: BTreeSet<String>,
}

/// `arch/expect-budget.toml`: how many `#[expect]` and `arch-allow` escapes each crate may hold.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExpectBudget {
    /// Allowed escapes per crate; a crate that is not listed has none.
    pub budget: BTreeMap<String, usize>,
}

/// `arch/error-budget.toml`: how many sites of each error-shape rule a crate may hold. One table per rule id,
/// one `crate = count` line per crate; a crate that is not listed has none.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ErrorBudget {
    /// Allowed sites per rule, then per crate.
    #[serde(flatten)]
    pub rules: BTreeMap<String, BTreeMap<String, usize>>,
}

impl ErrorBudget {
    /// Parses `arch/error-budget.toml`.
    pub fn parse(path: &str, text: &str) -> Result<Self, XtaskError> {
        parse(path, text)
    }

    /// The sites `krate` may hold for `rule`.
    pub fn allowed(&self, rule: &str, krate: &str) -> usize {
        self.rules
            .get(rule)
            .and_then(|crates| crates.get(krate))
            .copied()
            .unwrap_or(0)
    }
}

fn parse<T: for<'de> Deserialize<'de>>(path: &str, text: &str) -> Result<T, XtaskError> {
    toml::from_str(text).map_err(|source| XtaskError::Toml {
        path: path.to_owned(),
        source,
    })
}

impl ArchConfig {
    /// Parses `arch/arch.toml`.
    pub fn parse(path: &str, text: &str) -> Result<Self, XtaskError> {
        parse(path, text)
    }
}

impl ExpectBudget {
    /// Parses `arch/expect-budget.toml`.
    pub fn parse(path: &str, text: &str) -> Result<Self, XtaskError> {
        parse(path, text)
    }
}
