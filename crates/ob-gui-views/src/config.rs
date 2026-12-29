//! The `gui-views:` config section.
//!
//! Defaults are literals pinned by `defaults_are_pinned`. Only the root `config.yml` sets it: the limits bound what the shell
//! spawns and waits on, so a repo file must not loosen them.

use std::time::Duration as StdDuration;

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How the GUI shell reads and refreshes the data views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct GuiViewsSection {
    /// Time limit for one read or refresh request to the server.
    pub request_timeout: Duration,
    /// Wait before the shell reopens a closed change stream; doubles on each failure up to `reconnect-max`.
    pub reconnect_delay: Duration,
    /// The longest wait between two attempts to open the change stream while the server is away.
    pub reconnect_max: Duration,
    /// How long a button press may take: the server reads the repo's config before it answers.
    pub config_timeout: Duration,
    /// Whether an agent pane attaches to the session the server owns for the workspace instead of starting its own `claude`.
    pub agent_attach: bool,
    /// Whether the cursor of the focused terminal pane blinks.
    pub cursor_blink: bool,
    /// Whether the state glyphs of a machine at work move.
    pub animate: bool,
    /// How many terminal panes, and how many diffs, the window keeps at once; the least recently used go first.
    pub pane_cap: u16,
    /// The widest the workspace list gets, in logical pixels; a window 1100 wide or less caps it at 272.
    pub list_width: u16,
    /// Unused: the top pane is one row. Still accepted, so a config that sets it keeps loading.
    pub top_height: u16,
}

impl Default for GuiViewsSection {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from(Millis::from(5_000)),
            reconnect_delay: Duration::from(Millis::from(1_000)),
            reconnect_max: Duration::from(Millis::from(30_000)),
            config_timeout: Duration::from(Millis::from(10_000)),
            agent_attach: false,
            cursor_blink: true,
            animate: true,
            pane_cap: 1,
            list_width: 360,
            top_height: 300,
        }
    }
}

impl Section for GuiViewsSection {
    const NAME: &'static str = "gui-views";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[must_use]
pub fn std_duration(value: Duration) -> StdDuration {
    StdDuration::from_millis(u64::from(Millis::from(value)))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_pinned() {
        assert_eq!(
            serde_json::to_value(GuiViewsSection::default()).unwrap_or_default(),
            json!({
                "request-timeout": "5s",
                "reconnect-delay": "1s",
                "reconnect-max": "30s",
                "config-timeout": "10s",
                "agent-attach": false,
                "cursor-blink": true,
                "animate": true,
                "pane-cap": 1,
                "list-width": 360,
                "top-height": 300,
            })
        );
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got = GuiViewsSection::load(&json!({ "gui-views": { "reconnect-max": "2m" } }))
            .expect("loads");

        assert_eq!(std_duration(got.reconnect_max), StdDuration::from_secs(120));
        assert_eq!(
            got.request_timeout,
            GuiViewsSection::default().request_timeout
        );
    }

    #[rstest]
    #[case::bare_number(json!({ "request-timeout": 5 }))]
    #[case::unknown_key(json!({ "poll": "1s" }))]
    #[case::bad_unit(json!({ "config-timeout": "10x" }))]
    #[case::negative_width(json!({ "list-width": -1 }))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        let _error = GuiViewsSection::load(&json!({ "gui-views": section })).unwrap_err();
    }
}
