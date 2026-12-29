//! The `screensaver:` section, set only in the root `config.yml`.

use std::collections::BTreeMap;
use std::time::Duration;

use ob_section::{Reload, Scope, Section};
use ob_units::Millis;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::craft::Race;

/// When the window's screensaver starts and what it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ScreensaverSection {
    /// Whether it starts by itself; off, only the command palette starts it.
    pub enabled: bool,
    /// How long without input starts it, such as `5m`; more than zero.
    #[serde(deserialize_with = "above_zero")]
    #[schemars(with = "String")]
    pub idle: ob_units::Duration,
    /// Whether craft show their item id or workspace name, and mother ships their armada name.
    pub labels: bool,
    /// The race a repo flies, by repo name; a repo not listed gets one from its name.
    pub races: BTreeMap<String, Race>,
}

impl Default for ScreensaverSection {
    fn default() -> Self {
        Self {
            enabled: true,
            idle: ob_units::Duration::from(Millis::from(300_000_u64)),
            labels: true,
            races: BTreeMap::new(),
        }
    }
}

impl ScreensaverSection {
    /// How long without input starts it; none when it does not start by itself.
    #[must_use]
    pub fn idle_after(&self) -> Option<Duration> {
        self.enabled
            .then(|| Duration::from_millis(u64::from(self.idle.millis())))
    }
}

fn above_zero<'de, In: Deserializer<'de>>(input: In) -> Result<ob_units::Duration, In::Error> {
    let idle = ob_units::Duration::deserialize(input)?;
    if u64::from(idle.millis()) == 0 {
        return Err(serde::de::Error::custom("idle must be more than zero"));
    }

    Ok(idle)
}

impl Section for ScreensaverSection {
    const NAME: &'static str = "screensaver";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn it_is_on_after_five_idle_minutes_by_default() {
        assert_eq!(
            serde_json::to_value(ScreensaverSection::default()).unwrap_or_default(),
            json!({ "enabled": true, "idle": "5m", "labels": true, "races": {} })
        );
    }

    #[rstest]
    #[case::unset(json!({}), Some(300))]
    #[case::retimed(json!({ "idle": "90s" }), Some(90))]
    #[case::off(json!({ "enabled": false, "idle": "90s" }), None)]
    fn it_waits_only_when_enabled(#[case] set: Value, #[case] seconds: Option<u64>) {
        let section = ScreensaverSection::load(&json!({ "screensaver": set })).expect("loads");

        assert_eq!(section.idle_after(), seconds.map(Duration::from_secs));
    }

    #[test]
    fn a_race_is_pinned_by_its_lowercase_name() {
        let set = json!({ "screensaver": { "races": { "app": "stonekin" } } });
        let section = ScreensaverSection::load(&set).expect("loads");

        assert_eq!(
            section.races,
            BTreeMap::from([("app".to_owned(), Race::Stonekin)])
        );
    }

    #[rstest]
    #[case::no_wait(json!({ "idle": "0s" }))]
    #[case::bare_number(json!({ "idle": 300 }))]
    #[case::unknown_race(json!({ "races": { "app": "martians" } }))]
    #[case::unknown_key(json!({ "speed": 2 }))]
    fn a_bad_value_is_refused(#[case] set: Value) {
        ScreensaverSection::load(&json!({ "screensaver": set })).unwrap_err();
    }
}
