//! The `life:` config section: the tunables of the workspace lifecycle commands (the cleanup report's limits and what `rm` waits for).
//!
//! Every default is the constant the TypeScript scan hard-coded, written as a literal;
//! `defaults_are_the_old_constants` pins them. Only the root `config.yml` sets it: the limits bound what a scan
//! spawns, so a repo file must not loosen them.

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Workspace lifecycle tunables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct LifeSection {
    /// `overbridge cleanup`: the report of what each workspace and orphan folder is fit for.
    pub cleanup: Cleanup,
    /// `overbridge rm`: how long it lets git run, how long a process it stops gets to exit and how long its worker waits for the tab to close.
    pub remove: Remove,
}

/// The limits of a cleanup scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Cleanup {
    /// How long a `gh` read may run before it is killed and read as failed.
    pub gh_timeout: Duration,
    /// How long any other read, a fetch included, may run.
    pub git_timeout: Duration,
    /// How long a saved PR read is reused. Merged PRs never change and are kept for `immutable-max-age`.
    pub fact_ttl: Duration,
    /// How long a merged PR read is kept in the saved file.
    pub immutable_max_age: Duration,
    /// How many `gh` reads run at once.
    #[schemars(range(min = 1))]
    pub concurrency: u32,
    /// A scan reads a PR, then the PRs searched for its item, then each hit; more passes than this stop the scan.
    #[schemars(range(min = 1))]
    pub max_rounds: u32,
    /// PRs searched per work item.
    #[schemars(range(min = 1))]
    pub pr_search_limit: u32,
}

/// The limits of a workspace removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Remove {
    /// How long one git call (a worktree list, remove or prune) may run before it is killed.
    pub git_timeout: Duration,
    /// How long a process of the workspace gets to exit on SIGTERM before it is killed.
    pub term_grace: Duration,
    /// How long the background worker waits for the removed workspace's tab to close, so nothing in it still writes to the worktree.
    pub tab_gone_timeout: Duration,
    /// How often the worker looks at the tab list while it waits for the tab to close.
    pub tab_gone_poll: Duration,
}

impl Default for Remove {
    fn default() -> Self {
        Self {
            git_timeout: Duration::from(Millis::from(900_000)),
            term_grace: Duration::from(Millis::from(3_000)),
            tab_gone_timeout: Duration::from(Millis::from(5_000)),
            tab_gone_poll: Duration::from(Millis::from(100)),
        }
    }
}

impl Default for Cleanup {
    fn default() -> Self {
        Self {
            gh_timeout: Duration::from(Millis::from(30_000)),
            git_timeout: Duration::from(Millis::from(900_000)),
            fact_ttl: Duration::from(Millis::from(120_000)),
            immutable_max_age: Duration::from(Millis::from(2_592_000_000)),
            concurrency: 24,
            max_rounds: 6,
            pr_search_limit: 30,
        }
    }
}

impl Section for LifeSection {
    const NAME: &'static str = "life";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

impl LifeSection {
    /// This section from the root config's top-level mapping; the defaults when it is absent.
    ///
    /// # Errors
    /// The value does not fit: an unknown key, a wrong type, a bad unit or a count below 1.
    pub fn from_config(root: &serde_json::Value) -> Result<Self, ob_section::SectionError> {
        let section = <Self as Section>::load(root)?;
        let zero = [
            ("concurrency", section.cleanup.concurrency),
            ("max-rounds", section.cleanup.max_rounds),
            ("pr-search-limit", section.cleanup.pr_search_limit),
        ]
        .into_iter()
        .find(|(_key, value)| *value == 0);

        match zero {
            Some((key, _value)) => Err(ob_section::SectionError::new(
                "life",
                format!("cleanup.{key}: must be at least 1"),
            )),
            None => Ok(section),
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[test]
    fn defaults_are_the_old_constants() {
        assert_eq!(
            serde_json::to_value(LifeSection::default()).unwrap_or_default(),
            json!({ "cleanup": {
                "gh-timeout": "30s", "git-timeout": "15m", "fact-ttl": "2m", "immutable-max-age": "30d",
                "concurrency": 24, "max-rounds": 6, "pr-search-limit": 30,
            }, "remove": {
                "git-timeout": "15m", "term-grace": "3s", "tab-gone-timeout": "5s", "tab-gone-poll": "100ms",
            } })
        );
    }

    #[test]
    fn a_remove_key_overrides_one_default_only() {
        let got =
            LifeSection::from_config(&json!({ "life": { "remove": { "term-grace": "10s" } } }))
                .expect("loads");

        assert_eq!(got.remove.term_grace, Duration::from(Millis::from(10_000)));
        assert_eq!(got.remove.git_timeout, Remove::default().git_timeout);
    }

    #[test]
    fn a_set_key_overrides_one_default_only() {
        let got =
            LifeSection::from_config(&json!({ "life": { "cleanup": { "gh-timeout": "45s" } } }))
                .expect("loads");

        assert_eq!(got.cleanup.gh_timeout, Duration::from(Millis::from(45_000)));
        assert_eq!(got.cleanup.git_timeout, Cleanup::default().git_timeout);
    }

    #[rstest]
    #[case::unknown_key(json!({ "cleanup": { "gh-timeouts": "1s" } }))]
    #[case::bare_number(json!({ "cleanup": { "gh-timeout": 30 } }))]
    #[case::zero_count(json!({ "cleanup": { "concurrency": 0 } }))]
    #[case::zero_rounds(json!({ "cleanup": { "max-rounds": 0 } }))]
    #[case::zero_search(json!({ "cleanup": { "pr-search-limit": 0 } }))]
    #[case::unknown_remove_key(json!({ "remove": { "git-timeouts": "1s" } }))]
    #[case::bare_remove_number(json!({ "remove": { "term-grace": 3 } }))]
    #[case::bare_tab_number(json!({ "remove": { "tab-gone-timeout": 5 } }))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        LifeSection::from_config(&json!({ "life": section })).unwrap_err();
    }
}
