//! The settings view, from what `overbridge config settings` prints.

use ob_proto::gui::{ConfigSetting, ConfigSettings, ConfigSource, RepoConfig};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    pub file: String,
    pub settings: Vec<Entry>,
    pub repos: Vec<Repo>,
}

#[derive(Debug, Deserialize)]
pub struct Repo {
    pub name: String,
    pub settings: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub key: String,
    pub value: Value,
    pub source: ConfigSource,
    #[serde(default)]
    pub line: Option<u32>,
    pub per_repo: bool,
    pub restart: bool,
}

fn row(entry: Entry) -> ConfigSetting {
    ConfigSetting {
        key: entry.key,
        value: entry.value.to_string(),
        source: entry.source,
        line: entry.line,
        per_repo: entry.per_repo,
        restart: entry.restart,
    }
}

#[must_use]
pub fn settings(input: Input) -> ConfigSettings {
    ConfigSettings {
        file: input.file,
        settings: input.settings.into_iter().map(row).collect(),
        repos: input
            .repos
            .into_iter()
            .map(|repo| RepoConfig {
                name: repo.name,
                settings: repo.settings.into_iter().map(row).collect(),
            })
            .collect(),
    }
}
