//! The `actions:` config section: whether the daemon takes actions at all and how long one may run.
//!
//! Only the root `config.yml` sets it: an action runs a command as the user, so a repo file must not turn it on. It is off by default,
//! and the panes keep their own local path while it is off.

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Daemon actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ActionSection {
    /// Whether the daemon answers `POST /v1/action`. Off keeps every frontend on its own local path.
    pub enabled: bool,
    /// How long one action may run before its command is killed and the action counts as failed.
    pub run_timeout: Duration,
    /// How many finished actions the daemon remembers by idempotency key; a repeated key inside this window returns the first result.
    #[schemars(range(min = 1))]
    pub kept: u32,
    /// How many bytes of a command's output come back in the reply, from the end.
    pub output_tail: u32,
}

impl Default for ActionSection {
    fn default() -> Self {
        Self {
            enabled: false,
            run_timeout: Duration::from(Millis::from(600_000)),
            kept: 256,
            output_tail: 4096,
        }
    }
}

impl ActionSection {
    /// The section from the effective config; the default when it has none.
    ///
    /// # Errors
    /// When the section holds a key it does not know or a value of the wrong kind.
    pub fn from_config(effective: &serde_json::Value) -> Result<Self, ob_section::SectionError> {
        <Self as Section>::load(effective)
    }

    /// How long one action may run.
    #[must_use]
    pub fn limit(&self) -> std::time::Duration {
        std::time::Duration::from_millis(u64::from(Millis::from(self.run_timeout)))
    }

    /// How many finished actions are remembered.
    #[must_use]
    pub fn remembered(&self) -> usize {
        usize::try_from(self.kept).unwrap_or(usize::MAX)
    }

    /// How many bytes of output a reply carries.
    #[must_use]
    pub fn tail(&self) -> usize {
        usize::try_from(self.output_tail).unwrap_or(usize::MAX)
    }
}

impl Section for ActionSection {
    const NAME: &'static str = "actions";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_pinned_and_off() {
        assert_eq!(
            serde_json::to_value(ActionSection::default()).unwrap_or_default(),
            json!({ "enabled": false, "run-timeout": "10m", "kept": 256, "output-tail": 4096 })
        );
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got = ActionSection::load(&json!({ "actions": { "enabled": true } })).expect("loads");

        assert_eq!(
            (got.enabled, got.kept),
            (true, ActionSection::default().kept)
        );
    }

    #[test]
    fn an_unknown_key_is_refused() {
        ActionSection::load(&json!({ "actions": { "enable": true } })).unwrap_err();
    }
}
