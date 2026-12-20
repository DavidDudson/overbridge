//! The `mux:` config section: how a pane on a hidden tab keeps up.

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What a pane does while its tab is not the focused one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct MuxSection {
    /// How often a pane on a hidden tab still gathers and draws, so it is close to current when its tab is shown. The focused tab always polls.
    pub hidden_poll: Duration,
}

impl Default for MuxSection {
    fn default() -> Self {
        Self {
            hidden_poll: Duration::from(Millis::from(30_000)),
        }
    }
}

impl MuxSection {
    /// `hidden-poll` in whole milliseconds, for the pane clock.
    #[must_use]
    pub fn hidden_poll_ms(&self) -> i64 {
        i64::try_from(u64::from(Millis::from(self.hidden_poll))).unwrap_or(i64::MAX)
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
    fn a_set_interval_is_read_in_milliseconds() {
        let got = MuxSection::load(&json!({ "mux": { "hidden-poll": "2m" } })).expect("loads");

        assert_eq!(got.hidden_poll_ms(), 120_000);
    }
}
