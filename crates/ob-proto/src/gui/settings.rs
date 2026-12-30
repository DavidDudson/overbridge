//! Every setting with where it comes from, as the Settings screen reads it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

wire_enum! {
    ConfigSource {
        Config => "config",
        App => "app",
        Default => "default",
        Env => "env",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigSettings {
    /// The `config.yml` the lines are in.
    pub file: String,
    /// Every section key, and every other key `config.yml` or the app sets.
    pub settings: Vec<ConfigSetting>,
    /// What `repos.<name>` overrides.
    pub repos: Vec<RepoConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepoConfig {
    pub name: String,
    pub settings: Vec<ConfigSetting>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
