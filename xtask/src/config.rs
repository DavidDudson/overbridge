//! The data the rules compare the code against: `arch/arch.toml` and `arch/expect-budget.toml`.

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
