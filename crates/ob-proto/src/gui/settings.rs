//! Every setting with where it comes from, as the Settings screen reads it.

use serde::{Deserialize, Serialize};

wire_enum! {
    ConfigSource {
        Config => "config",
        App => "app",
        Default => "default",
        Env => "env",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigSettings {
    /// The `config.yml` the lines are in.
    pub file: String,
    /// Every section key, and every other key `config.yml` or the app sets.
    pub settings: Vec<ConfigSetting>,
    /// What `repos.<name>` overrides.
    pub repos: Vec<RepoConfig>,
    /// Every repo in `repos.toml`, by name.
    #[serde(default)]
    pub registered: Vec<RegisteredRepo>,
}

wire_enum! {
    RepoOnGithub {
        Found => "found",
        Moved => "moved",
        NoRemote => "no-remote",
        NotRead => "not-read",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct RegisteredRepo {
    pub name: String,
    pub github: RepoOnGithub,
    /// The `owner/name` its URL gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// The `owner/name` GitHub redirects `slug` to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// The shell its commands run in; empty for none.
    pub shell: String,
    /// Whether the shell is set for this repo, not for all of them.
    pub own_shell: bool,
    /// The line of `config.yml` that sets that shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_line: Option<u32>,
    /// The workspaces that hold it.
    pub workspaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RepoConfig {
    pub name: String,
    pub settings: Vec<ConfigSetting>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigSetting {
    /// Dotted, as a change names it.
    pub key: String,
    /// The value as JSON text.
    pub value: String,
    pub source: ConfigSource,
    /// The line of `config.yml` that sets it; the app cannot change it then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Whether one repo may override it.
    #[serde(rename = "perRepo")]
    pub per_repo: bool,
    /// Whether a saved value waits for the daemon to restart.
    pub restart: bool,
}
