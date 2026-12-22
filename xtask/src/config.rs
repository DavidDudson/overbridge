//! The data the rules compare the code against: `arch/arch.toml`.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::Failure;

/// `arch/arch.toml`: the layer map and which crates are core.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Arch {
    /// Layer number per workspace crate; a crate may depend only on strictly lower layers.
    pub layers: BTreeMap<String, u8>,
    /// The functional-core crates, which get the strict rules.
    pub core: Core,
    /// What each layer number is for; every layer in `layers` needs a name, so a layer is an intent.
    #[serde(default, rename = "layer-names")]
    pub layer_names: BTreeMap<String, String>,
}

/// The `[core]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Core {
    /// Crate names.
    pub crates: BTreeSet<String>,
    /// Core crates at the edge (wire types) where raw primitives in public signatures are allowed.
    #[serde(default, rename = "raw-ok")]
    pub raw_ok: BTreeSet<String>,
}

fn parse<T: for<'de> Deserialize<'de>>(path: &str, text: &str) -> Result<T, Failure> {
    toml::from_str(text).map_err(|source| Failure::Toml {
        path: path.to_owned(),
        source: Box::new(source),
    })
}

impl Arch {
    /// Parses `arch/arch.toml`.
    ///
    /// # Errors
    /// [`Failure::Toml`] when `text` is not valid TOML for the arch config.
    pub fn parse(path: &str, text: &str) -> Result<Self, Failure> {
        parse(path, text)
    }
}
