//! The `mux:` config section. Nothing reads it; a config that sets it still loads.

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a pane does while its tab is not the focused one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub(crate) struct MuxSection {
    /// How often a pane on a hidden tab gathers and draws, to be near current when shown. The focused tab
    /// always polls.
    pub hidden_poll: Duration,
}

impl Default for MuxSection {
    fn default() -> Self {
        Self {
            hidden_poll: Duration::from(Millis::from(30_000)),
        }
    }
}

impl Section for MuxSection {
    const NAME: &'static str = "mux";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn the_default_interval_is_thirty_seconds() {
        assert_eq!(
            serde_json::to_value(MuxSection::default()).unwrap_or_default(),
            json!({ "hidden-poll": "30s" })
        );
    }

    #[test]
    fn a_set_interval_loads() {
        let got = MuxSection::load(&json!({ "mux": { "hidden-poll": "2m" } })).expect("loads");

        assert_eq!(got.hidden_poll, Duration::from(Millis::from(120_000)));
    }
}
