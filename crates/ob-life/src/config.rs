//! The `life:` config section: the tunables of the workspace lifecycle commands (the cleanup report's limits, what `rm` waits for and `start --many`'s pacing).
//!
//! Every default is written as a literal and `defaults_are_pinned` pins them. Only the root `config.yml` sets it: the limits bound what a scan
//! spawns, so a repo file must not loosen them.

use ob_section::{Reload, Scope, Section};
use ob_units::{Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Workspace lifecycle tunables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct LifeSection {
    /// `overbridge cleanup`: the report of what each workspace and orphan folder is fit for.
    pub cleanup: Cleanup,
    /// `overbridge rm`: how long it lets git run, how long a process it stops gets to exit and how long its worker waits for the tab to close.
    pub remove: Remove,
    /// `overbridge start <repo> <id>... --many`: how many starts run at once and how a batch is paced.
    pub start_many: StartMany,
    /// `overbridge branches prune`: the regular cull of local branches no workspace holds, which the server's sweep runs.
    pub branches: Branches,
    /// Least time between two runs of the server's merged-PR sweep (`overbridge top sweep`); the server looks every 5s, so less than that runs every 5s.
    pub sweep_interval: Duration,
}

impl Default for LifeSection {
    fn default() -> Self {
        Self {
            cleanup: Cleanup::default(),
            remove: Remove::default(),
            start_many: StartMany::default(),
            branches: Branches::default(),
            sweep_interval: Duration::from(Millis::from(60_000)),
        }
    }
}

/// The server's regular branch cull. Only the root `config.yml` sets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Branches {
    /// Whether the server's sweep runs `branches prune --auto` at all.
    pub enabled: bool,
    /// Least time between two automatic culls.
    pub interval: Duration,
    /// Whether the first automatic cull only reports what it would delete (in `<meta>/branches-prune.log`); later ones delete.
    pub dry_run_first: bool,
    /// The remote leftovers of merged PRs, deleted by the same automatic cull (after `enabled` and `dry-run-first`).
    pub remote: RemoteCull,
}

impl Default for Branches {
    fn default() -> Self {
        Self {
            enabled: true,
            interval: Duration::from(Millis::from(21_600_000)),
            dry_run_first: true,
            remote: RemoteCull::default(),
        }
    }
}

/// The automatic cull of remote branches: `branches prune --remote --delete` for each opted-in repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct RemoteCull {
    /// Repos whose remote branches the sweep deletes; empty (the default) deletes none.
    pub repos: Vec<String>,
    /// Globs of branch names the cull never deletes, on top of the repo's branch-protection rules.
    pub keep: Vec<String>,
    /// How old a merge must be before its branch may go.
    pub grace: Duration,
}

impl Default for RemoteCull {
    fn default() -> Self {
        Self {
            repos: Vec::new(),
            keep: Vec::new(),
            grace: Duration::from(Millis::from(604_800_000)),
        }
    }
}

/// The pacing of a `start --many` batch. `--jobs`, `--wait-seconds` and `--stagger-seconds` override the default jobs, `wait` and `stagger` for one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct StartMany {
    /// Most parallel starts when `--jobs` is not given: half the CPUs, at least 1 and at most this.
    #[schemars(range(min = 1))]
    pub max_jobs: u32,
    /// How long a batch waits for the machine-pressure loop to let starts go on before the rest are skipped.
    pub wait: Duration,
    /// Least time between two launches, so a batch does not queue every new agent's first checks at once; `0s` launches back to back.
    pub stagger: Duration,
    /// Checks that may wait in the check queue before a launch is held (for at most `wait`); 0 never holds.
    pub max_queue_waiting: u32,
    /// How long one `overbridge start` child may run before it is killed and counted as failed.
    pub child_timeout: Duration,
    /// How long the scheduler sleeps between looks at the machine, the stagger gap and the queue.
    pub poll: Duration,
    /// How long `overbridge rm` may run when it removes a workspace a failed start left half made.
    pub remove_timeout: Duration,
}

impl Default for StartMany {
    fn default() -> Self {
        Self {
            max_jobs: 4,
            wait: Duration::from(Millis::from(120_000)),
            stagger: Duration::from(Millis::from(10_000)),
            max_queue_waiting: 6,
            child_timeout: Duration::from(Millis::from(600_000)),
            poll: Duration::from(Millis::from(1_000)),
            remove_timeout: Duration::from(Millis::from(900_000)),
        }
    }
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
    /// This section from the root `config.yml` under `root`; the defaults when there is none.
    ///
    /// # Errors
    /// The file does not parse, or its section does not fit.
    pub fn from_root(root: &std::path::Path) -> Result<Self, ob_section::SectionError> {
        let Ok(text) = std::fs::read_to_string(root.join("config.yml")) else {
            return Ok(Self::default());
        };
        let top = ob_cli::parse_yaml(&text, "config.yml")
            .map_err(|fault| ob_section::SectionError::new("life", fault.to_string()))?;

        Self::from_config(&top)
    }

    /// This section from the root config's top-level mapping; the defaults when it is absent.
    ///
    /// # Errors
    /// The value does not fit: an unknown key, a wrong type, a bad unit or a count below 1.
    pub fn from_config(root: &serde_json::Value) -> Result<Self, ob_section::SectionError> {
        let section = <Self as Section>::load(root)?;
        let zero = [
            ("cleanup.concurrency", section.cleanup.concurrency),
            ("cleanup.max-rounds", section.cleanup.max_rounds),
            ("cleanup.pr-search-limit", section.cleanup.pr_search_limit),
            ("start-many.max-jobs", section.start_many.max_jobs),
        ]
        .into_iter()
        .find(|(_key, value)| *value == 0);

        match zero {
            Some((key, _value)) => Err(ob_section::SectionError::new(
                "life",
                format!("{key}: must be at least 1"),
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
    fn defaults_are_pinned() {
        assert_eq!(
            serde_json::to_value(LifeSection::default()).unwrap_or_default(),
            json!({ "cleanup": {
                "gh-timeout": "30s", "git-timeout": "15m", "fact-ttl": "2m", "immutable-max-age": "30d",
                "concurrency": 24, "max-rounds": 6, "pr-search-limit": 30,
            }, "remove": {
                "git-timeout": "15m", "term-grace": "3s", "tab-gone-timeout": "5s", "tab-gone-poll": "100ms",
            }, "start-many": {
                "max-jobs": 4, "wait": "2m", "stagger": "10s", "max-queue-waiting": 6,
                "child-timeout": "10m", "poll": "1s", "remove-timeout": "15m",
            }, "branches": { "enabled": true, "interval": "6h", "dry-run-first": true,
                "remote": { "repos": [], "keep": [], "grace": "7d" } },
                "sweep-interval": "1m" })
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
    fn the_remote_cull_is_off_until_a_repo_opts_in() {
        let got = LifeSection::from_config(&json!({ "life": { "branches": { "remote": {
            "repos": ["app"], "keep": ["release/*"], "grace": "14d"
        } } } }))
        .expect("loads")
        .branches
        .remote;

        assert_eq!(
            (
                LifeSection::default().branches.remote.repos.is_empty(),
                got.repos,
                got.keep,
                got.grace
            ),
            (
                true,
                vec!["app".to_owned()],
                vec!["release/*".to_owned()],
                Duration::from(Millis::from(1_209_600_000))
            )
        );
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
    #[case::zero_jobs(json!({ "start-many": { "max-jobs": 0 } }))]
    #[case::unknown_start_key(json!({ "start-many": { "jobs": 2 } }))]
    #[case::unknown_branches_key(json!({ "branches": { "every": "1h" } }))]
    #[case::bare_branches_number(json!({ "branches": { "interval": 60 } }))]
    #[case::unknown_remote_key(json!({ "branches": { "remote": { "enabled": true } } }))]
    #[case::bare_remote_grace(json!({ "branches": { "remote": { "grace": 7 } } }))]
    #[case::remote_repo_not_a_list(json!({ "branches": { "remote": { "repos": "app" } } }))]
    fn a_bad_value_is_refused(#[case] section: serde_json::Value) {
        LifeSection::from_config(&json!({ "life": section })).unwrap_err();
    }
}
