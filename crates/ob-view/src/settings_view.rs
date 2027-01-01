//! The settings view, from what `overbridge config settings` prints.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::gui::{
    ButtonList, ButtonPlace, ConfigButton, ConfigButtonKind, ConfigSetting, ConfigSettings,
    ConfigSource, ModRow, RegisteredRepo, RepoConfig, RepoOnGithub,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Input {
    pub file: String,
    pub settings: Vec<Entry>,
    pub repos: Vec<Repo>,
    pub buttons: ButtonsIn,
    pub mods: Vec<ModRow>,
    /// By repo name, the GitHub slug its `repos.toml` URL gives.
    pub registry: BTreeMap<String, Option<String>>,
    /// The repos the default-branch CI read found on GitHub.
    pub seen: BTreeSet<String>,
    /// By repo name, the slug GitHub redirects its own to.
    pub moved: BTreeMap<String, String>,
    /// By repo name, the workspaces that hold it.
    pub workspaces: BTreeMap<String, Vec<String>>,
}

/// The configured buttons of `defaults`, and of each owner and repo that lists its own.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ButtonsIn {
    pub defaults: Vec<ButtonIn>,
    pub owners: BTreeMap<String, Vec<ButtonIn>>,
    pub repos: BTreeMap<String, Vec<ButtonIn>>,
    /// Each owner's `button-layout`.
    pub layouts: BTreeMap<String, Vec<ButtonPlace>>,
}

#[derive(Debug, Deserialize)]
pub struct ButtonIn {
    pub id: String,
    pub label: String,
    pub kind: ConfigButtonKind,
    #[serde(default)]
    pub status: bool,
    #[serde(default)]
    pub left: bool,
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

/// The Repos page row for `name`.
fn registered(input: &Input, name: &str, slug: Option<&String>) -> RegisteredRepo {
    let own = input
        .repos
        .iter()
        .find(|repo| repo.name == name)
        // a mapping is listed as its leaves, of which `enter` is the shell
        .and_then(|repo| {
            repo.settings
                .iter()
                .find(|entry| ["shell", "shell.enter"].contains(&entry.key.as_str()))
        });
    let shared = [
        "defaults.shell",
        "defaults.shell.enter",
        "shell",
        "shell.enter",
    ]
    .iter()
    .find_map(|key| input.settings.iter().find(|entry| entry.key == *key));
    // its own shell, else the one every repo takes
    let shell = own.or(shared);
    let moved_to = input.moved.get(name).cloned();
    let github = match (slug, &moved_to) {
        (None, _) => RepoOnGithub::NoRemote,
        (Some(_), Some(_)) => RepoOnGithub::Moved,
        (Some(_), None) if input.seen.contains(name) => RepoOnGithub::Found,
        (Some(_), None) => RepoOnGithub::NotRead,
    };

    RegisteredRepo {
        name: name.to_owned(),
        github,
        slug: slug.cloned(),
        moved_to,
        shell: shell
            .and_then(|entry| entry.value.as_str())
            .unwrap_or_default()
            .to_owned(),
        own_shell: own.is_some(),
        shell_line: shell.and_then(|entry| entry.line),
        workspaces: input.workspaces.get(name).cloned().unwrap_or_default(),
    }
}

fn button_list(
    repo: Option<&str>,
    buttons: &[ButtonIn],
    owner_layout: Option<&Vec<ButtonPlace>>,
) -> ButtonList {
    ButtonList {
        owner_layout: owner_layout.cloned(),
        repo: repo.map(str::to_owned),
        buttons: buttons
            .iter()
            .map(|button| ConfigButton {
                id: button.id.clone(),
                label: button.label.clone(),
                kind: button.kind,
                status: button.status,
                left: button.left,
            })
            .collect(),
    }
}

/// The list every repo takes, then each registered repo's: its own, else its owner's, else that one.
fn button_lists(input: &Input) -> Vec<ButtonList> {
    let held = &input.buttons;
    let of = |name: &str, slug: Option<&String>| {
        let owner = slug
            .and_then(|slug| slug.split_once('/'))
            .map(|(owner, _)| owner.to_lowercase());
        let buttons = held.repos.get(name).or_else(|| {
            let owner = owner.as_deref()?;

            held.owners
                .iter()
                .find(|(login, _)| login.to_lowercase() == owner)
                .map(|(_, buttons)| buttons)
        });

        let layout = owner.as_deref().and_then(|owner| {
            held.layouts
                .iter()
                .find(|(login, _)| login.to_lowercase() == owner)
                .map(|(_, layout)| layout)
        });

        button_list(Some(name), buttons.unwrap_or(&held.defaults), layout)
    };

    std::iter::once(button_list(None, &held.defaults, None))
        .chain(
            input
                .registry
                .iter()
                .map(|(name, slug)| of(name, slug.as_ref())),
        )
        .collect()
}

#[must_use]
pub fn settings(input: Input) -> ConfigSettings {
    let buttons = button_lists(&input);
    let listed = input
        .registry
        .iter()
        .map(|(name, slug)| registered(&input, name, slug.as_ref()))
        .collect();

    ConfigSettings {
        buttons,
        mods: input.mods,
        registered: listed,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_written_as_a_mapping_is_its_enter_command() {
        let entry = Entry {
            key: "defaults.shell.enter".to_owned(),
            value: "nix develop".into(),
            source: ConfigSource::Config,
            line: Some(3),
            per_repo: true,
            restart: false,
        };
        let input = Input {
            settings: vec![entry],
            ..Input::default()
        };

        let row = registered(&input, "web", None);

        assert_eq!(
            (row.shell.as_str(), row.shell_line),
            ("nix develop", Some(3))
        );
    }
}
