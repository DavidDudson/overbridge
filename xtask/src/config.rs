use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::Failure;

/// `arch/arch.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Arch {
    /// A crate may depend only on strictly lower layers.
    pub layers: BTreeMap<String, u8>,
    /// These get the strict rules.
    pub core: Core,
    /// Every layer in `layers` needs a name, so a layer is an intent.
    #[serde(default, rename = "layer-names")]
    pub layer_names: BTreeMap<String, String>,
    #[serde(default)]
    pub providers: Providers,
    /// How often engine sources may name each provider.
    #[serde(default, rename = "provider-names")]
    pub provider_names: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Providers {
    /// The only crates that may depend on an `ob-provider-*` crate.
    #[serde(default)]
    pub roots: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Core {
    pub crates: BTreeSet<String>,
    /// Wire-type crates where raw primitives in public signatures are allowed.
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
    /// # Errors
    /// [`Failure::Toml`] when `text` is not valid arch config TOML.
    pub fn parse(path: &str, text: &str) -> Result<Self, Failure> {
        parse(path, text)
    }
}
