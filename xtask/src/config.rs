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
    /// What each layer number is for; every layer in `layers` needs a name, so a layer is an intent.
    #[serde(default, rename = "layer-names")]
    pub layer_names: BTreeMap<String, String>,
    /// Workspace dependencies one crate may have.
    #[serde(default, rename = "fan-out")]
    pub fan_out: Ceilings,
    /// Modules per crate that sit in an import cycle, ceilings only.
    #[serde(default, rename = "module-cycles")]
    pub module_cycles: Ceilings,
    /// `pub` items per crate.
    #[serde(default, rename = "pub-budget")]
    pub pub_budget: Ceilings,
    /// `pub mod` items per crate.
    #[serde(default, rename = "pub-mod")]
    pub pub_mod: Ceilings,
    /// Line ceilings per file.
    #[serde(default, rename = "file-lines")]
    pub file_lines: FileLines,
    /// `#[allow]` or `#[expect]` of a panic-family lint outside tests, per crate.
    #[serde(default, rename = "panic-allow")]
    pub panic_allow: Ceilings,
    /// Functions returning `Result<_, String>`, `Result<_, &str>` or `Result<_, Box<dyn Error>>`, per crate.
    #[serde(default, rename = "stringly-error")]
    pub stringly_error: Ceilings,
    /// `anyhow` uses outside a binary's `main.rs`, per crate.
    #[serde(default, rename = "anyhow-in-lib")]
    pub anyhow_in_lib: Ceilings,
    /// Runtime `assert!`-family macros outside tests, per crate.
    #[serde(default, rename = "assert-in-src")]
    pub assert_in_src: Ceilings,
}

/// A per-crate ceiling table: a crate may hold up to `default` unless `crates` names it. A ceiling may
/// go down, and one above the real count is itself a finding, so the numbers only shrink.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct Ceilings {
    /// Ceiling of a crate that has no entry.
    #[serde(default)]
    pub default: usize,
    /// Ceiling per crate name.
    #[serde(default)]
    pub crates: BTreeMap<String, usize>,
}

/// The `[file-lines]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileLines {
    /// Most lines a file may have.
    #[serde(default = "default_max_lines")]
    pub max: usize,
    /// Ceilings of files that are already longer, keyed by repo-relative path.
    #[serde(default)]
    pub allow: BTreeMap<String, usize>,
}

impl Default for FileLines {
    fn default() -> Self {
        Self {
            max: default_max_lines(),
            allow: BTreeMap::new(),
        }
    }
}

const fn default_max_lines() -> usize {
    1000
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
    ///
    /// # Errors
    /// [`XtaskError::Toml`] when `text` is not valid TOML for the arch config.
    pub fn parse(path: &str, text: &str) -> Result<Self, XtaskError> {
        parse(path, text)
    }
}

impl ExpectBudget {
    /// Parses `arch/expect-budget.toml`.
    ///
    /// # Errors
    /// [`XtaskError::Toml`] when `text` is not valid TOML for the expect budget.
    pub fn parse(path: &str, text: &str) -> Result<Self, XtaskError> {
        parse(path, text)
    }
}
