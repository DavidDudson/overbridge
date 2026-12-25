//! The `armada:` section. Only the root `config.yml` sets it, since an armada starts agents by itself.

use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Mode;

/// The `armada:` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ArmadaSection {
    /// What unblocks an item when `armada create` names no `--mode`.
    pub mode: Mode,
    /// The most items of one armada with an agent working at once; an open PR and a blocked item do not count.
    pub max_parallel: u32,
}

impl Default for ArmadaSection {
    fn default() -> Self {
        Self {
            mode: Mode::Merge,
            max_parallel: 4,
        }
    }
}

impl Section for ArmadaSection {
    const NAME: &'static str = "armada";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_empty_section_merges_and_runs_four() {
        let section = ArmadaSection::default();

        assert_eq!((section.mode, section.max_parallel), (Mode::Merge, 4));
    }
}
