//! The `stack:` config section.
//!
//! Every key has a default, so an empty config is valid. A repo's `overbridge.yml` may set it; the root `config.yml`
//! holds the default for every repo. `thresholds` override single numbers of the `intensity` preset.

use ob_section::{Reload, Scope, Section, SectionError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How a stack is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// A real `gh stack`: the extension tracks the layers, rebases them and links the PRs.
    GhStack,
    /// Plain branches, each based on the previous one, each PR targeting the previous branch. No `gh stack`.
    Branch,
    /// No stack: one branch per item, every PR targets the default branch, conflicts with it are merged or rebased away.
    None,
}

/// What happens when a stack would pass `max-depth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnDepth {
    /// The layers past the cap are squashed into the top allowed layer.
    Squash,
    /// Refuse to build a stack past the cap.
    Refuse,
}

/// How hard to push work into small PRs and stacks. Each level fills the numbers in `thresholds` that are not set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Intensity {
    /// No advice: the plan keeps the layers as given, only `max-depth` applies.
    Off,
    /// Split only what is far too big; a change under 800 lines stays one PR.
    Low,
    /// Aim for PRs a reviewer finishes in one sitting; independent work becomes sibling PRs.
    Medium,
    /// Small PRs everywhere: split early, keep one-PR changes tiny.
    High,
}

/// Single numbers that replace the `intensity` preset. `0` turns that rule off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Thresholds {
    /// A change of at most this many changed lines (added plus removed) stays one PR with several commits instead of a stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub single_pr_lines: Option<u32>,
    /// The size a layer aims for, in changed lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_lines: Option<u32>,
    /// A layer with fewer changed lines than this is merged into a neighbour: too small to be worth a PR of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_lines: Option<u32>,
    /// A layer with more changed lines than this must be split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    /// A layer touching more files than this must be split.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_files: Option<u32>,
    /// Independent changes become sibling PRs on the default branch instead of layers of one stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub siblings: Option<bool>,
}

/// The `stack:` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct StackSection {
    /// How a stack is built.
    pub style: Style,
    /// The most layers one stack may have; `0` is unlimited. Sibling PRs on the default branch do not count.
    pub max_depth: u32,
    /// What to do with a stack past `max-depth`.
    pub on_depth: OnDepth,
    /// How hard to push work into small PRs and stacks.
    pub intensity: Intensity,
    /// Overrides of single numbers of the intensity preset.
    pub thresholds: Thresholds,
}

impl Default for StackSection {
    fn default() -> Self {
        Self {
            style: Style::GhStack,
            max_depth: 4,
            on_depth: OnDepth::Squash,
            intensity: Intensity::Medium,
            thresholds: Thresholds::default(),
        }
    }
}

impl Section for StackSection {
    const NAME: &'static str = "stack";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Repo;
}

impl StackSection {
    /// This section from the effective config's top-level mapping; the defaults when it is absent.
    ///
    /// # Errors
    /// The value does not fit: an unknown key, a wrong type, or a `min-lines` above `max-lines`.
    pub fn from_config(root: &serde_json::Value) -> Result<Self, SectionError> {
        <Self as Section>::load(root)?.checked()
    }

    /// This section when its thresholds agree with each other.
    ///
    /// # Errors
    /// `min-lines` is above `max-lines`, whether set or taken from the intensity.
    pub fn checked(self) -> Result<Self, SectionError> {
        let section = self;
        let policy = crate::Policy::of(&section);

        if policy.min_lines > 0 && policy.max_lines > 0 && policy.min_lines > policy.max_lines {
            return Err(SectionError::new(
                "stack",
                format!(
                    "thresholds: min-lines {} is above max-lines {}",
                    policy.min_lines, policy.max_lines
                ),
            ));
        }

        Ok(section)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_the_documented_literals() {
        assert_eq!(
            serde_json::to_value(StackSection::default()).unwrap_or_default(),
            json!({
                "style": "gh-stack", "max-depth": 4, "on-depth": "squash",
                "intensity": "medium", "thresholds": {},
            })
        );
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got = StackSection::from_config(&json!({"stack": {"style": "none"}})).expect("loads");

        assert_eq!(got.style, Style::None);
        assert_eq!(got.max_depth, 4);
    }

    #[rstest]
    #[case::unknown_key(json!({"stlye": "none"}))]
    #[case::unknown_style(json!({"style": "jj"}))]
    #[case::unknown_intensity(json!({"intensity": "extreme"}))]
    #[case::textual_depth(json!({"max-depth": "deep"}))]
    #[case::unknown_threshold(json!({"thresholds": {"max-line": 5}}))]
    #[case::min_above_max(json!({"thresholds": {"min-lines": 900, "max-lines": 500}}))]
    #[case::min_above_preset_max(json!({"intensity": "high", "thresholds": {"min-lines": 500}}))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        StackSection::from_config(&json!({"stack": section})).unwrap_err();
    }
}
