//! The `release:` config section: how a repo releases.
//!
//! The root `config.yml` sets it, for every repo or under `repos.<name>`; a repo file never does, since these facts
//! decide what overbridge reads and asks of GitHub. Without `start`, a repo has no release information.

pub mod read;
pub mod steps;

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const STALE_AFTER_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// How a release starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Start {
    /// CI tags the default branch.
    CiTags,
    /// A person pushes a tag.
    PushTag,
    /// Every merge releases.
    EveryMerge,
}

/// When a change counts as released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReleasedWhen {
    /// A tag holds it.
    Tagged,
    /// A GitHub release holds it.
    Published,
    /// A production deployment holds it.
    Deployed,
}

/// The `release:` section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct ReleaseSection {
    /// How a release starts; unset shows no release information.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// The workflow file that releases, such as `release.yml`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// The tags that are releases, `*` matching any text.
    pub tag_pattern: String,
    /// Whether a person approves before a change reaches production.
    pub ask_before_production: bool,
    /// When a change counts as released.
    pub released_when: ReleasedWhen,
    /// The deployment environment that `released-when: deployed` and the Production step read.
    pub production_environment: String,
    /// The deployment environment shown as a staging step; unset shows none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging_environment: Option<String>,
    /// How long a merged change may stay unreleased before it is flagged.
    pub stale_after: Duration,
}

impl Default for ReleaseSection {
    fn default() -> Self {
        Self {
            start: None,
            workflow: None,
            tag_pattern: "v*".to_owned(),
            ask_before_production: true,
            released_when: ReleasedWhen::Published,
            production_environment: "production".to_owned(),
            staging_environment: None,
            stale_after: Duration::from(Millis::from(STALE_AFTER_MS)),
        }
    }
}

impl Section for ReleaseSection {
    const NAME: &'static str = "release";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::RootPerRepo;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn an_absent_block_releases_nothing_and_asks_before_production() {
        let got = ReleaseSection::load(&json!({})).map(|section| {
            (
                section.start,
                section.tag_pattern,
                section.ask_before_production,
                section.released_when,
                section.stale_after.to_string(),
            )
        });

        assert_eq!(
            got,
            Ok((
                None,
                "v*".to_owned(),
                true,
                ReleasedWhen::Published,
                "7d".to_owned()
            ))
        );
    }

    #[rstest]
    #[case::start(json!({"start": "ci-tags"}), true)]
    #[case::unknown_start(json!({"start": "weekly"}), false)]
    #[case::unknown_released_when(json!({"released-when": "merged"}), false)]
    #[case::unknown_key(json!({"workflows": "release.yml"}), false)]
    #[case::bare_days(json!({"stale-after": 7}), false)]
    fn unknown_values_are_rejected(#[case] block: Value, #[case] loads: bool) {
        let got = ReleaseSection::load(&json!({ "release": block }));

        assert_eq!(got.is_ok(), loads, "{got:?}");
    }
}
