//! Every setting the Settings screen lists, with where each comes from, and the batch of changes it sends back.

use ob_shellview::Vocabulary;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ob_section::{Reload, Scope};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::app_settings::{Change, locked_line, read_app_settings, read_optional};
use crate::comments::default_mode;
use crate::error::ConfigError;
use crate::layering::overlay;
use crate::repo::{CHECK_QUEUE_KEYS, HOOK_NAMES, default_config};
use crate::schema::unknown_key_problem;
use crate::sections::{Registry, Source, layers_for, leaves, with_app};
use crate::{ROOT_CONFIG_FILE, RootLayers, load_root_layers, parse_yaml};

/// Top-level keys that group other keys and are not settings themselves.
const GROUPS: [&str; 2] = ["owners", "repos"];
/// Keys outside every section that the daemon reads only when it starts.
const AT_START: [&str; 2] = ["perf.live-export", "watch.webhooks"];
/// Keys whose value is one setting even when it is a mapping, spelled without `defaults.`.
const WHOLE: [&str; 2] = ["ide", "shell"];
type Unset = (&'static str, fn() -> Value);
/// Keys outside every section that the Settings screen has a row for, with what each is when nothing sets it.
const UNSET: [Unset; 28] = [
    ("mods-off", || Value::Array(Vec::new())),
    ("agent-roles.orchestrator.model", || Value::Null),
    ("agent-roles.orchestrator.effort", || Value::Null),
    ("agent-roles.implementer.model", || Value::Null),
    ("agent-roles.implementer.effort", || Value::Null),
    ("agent-roles.reviewer.model", || Value::Null),
    ("agent-roles.reviewer.effort", || Value::Null),
    ("agent-roles.check-wake.model", || Value::Null),
    ("agent-roles.check-wake.effort", || Value::Null),
    ("agent-roles.planning.model", || Value::Null),
    ("agent-roles.planning.effort", || Value::Null),
    ("defaults.ide", || Value::Null),
    ("defaults.shell", || Value::Null),
    ("defaults.icebox.idle-days", || Value::Null),
    ("guard.browser-mcp", || Value::Bool(false)),
    ("guard.deny", || Value::Array(Vec::new())),
    ("github-orgs", || Value::Array(Vec::new())),
    ("skill-extensions", || Value::Array(Vec::new())),
    ("defaults.button-layout", || Value::Array(Vec::new())),
    // unset, it follows the person's role in each repo
    ("defaults.agent.local-review", || Value::Null),
    ("defaults.agent.approvals.comments", || Value::Bool(true)),
    ("defaults.agent.approvals.agent-files", || {
        Value::Bool(false)
    }),
    ("defaults.agent.approvals.readmes", || Value::Bool(false)),
    ("defaults.agent.approvals.docs", || Value::Bool(false)),
    ("defaults.loop.approve", || Value::from("ask")),
    ("defaults.agent.pr-open", || Value::from("draft")),
    ("watch.automerge", || Value::Bool(true)),
    ("defaults.agent.auto-merge", || Value::Bool(false)),
];

/// As `leaves`, but a map with a dot in a key stays whole: a dotted change key could not name its entries.
fn settable<'a>(value: &'a Value, path: &str, out: &mut Vec<(String, &'a Value)>) {
    match value.as_object() {
        Some(map)
            if !map.is_empty()
                && !map.keys().any(|key| key.contains('.'))
                && !WHOLE.contains(&path.strip_prefix("defaults.").unwrap_or(path)) =>
        {
            for (key, child) in map {
                let below = [path, key.as_str()].map(str::to_owned);
                let below = if path.is_empty() {
                    key.clone()
                } else {
                    below.join(".")
                };

                settable(child, &below, out);
            }
        }
        _ => out.push((path.to_owned(), value)),
    }
}

/// Whether `key` is `name` or a key below it.
fn at_or_under(key: &str, name: &str) -> bool {
    key.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn camel(name: &str) -> String {
    let mut words = name.split('-');
    let first = words.next().unwrap_or_default().to_owned();

    words.fold(first, |mut joined, word| {
        let mut letters = word.chars();
        joined.extend(letters.next().map(|letter| letter.to_ascii_uppercase()));
        joined.extend(letters);
        joined
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingSource {
    /// `config.yml` sets it: the app cannot change it.
    Config,
    App,
    Default,
    Env,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingEntry {
    /// Dotted, as [`Change::key`] takes it.
    pub key: String,
    pub value: Value,
    pub source: SettingSource,
    /// The 1-based line of `config.yml` that sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Whether one repo may override it.
    pub per_repo: bool,
    /// Whether a saved value waits for the daemon to restart.
    pub restart: bool,
}

/// A configured button as the screen lists it: never its command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonEntry {
    pub id: String,
    pub label: String,
    /// `url`, `run` or `status`.
    pub kind: &'static str,
    /// Whether it has a `status` command, without which the window's header has nothing to draw.
    pub status: bool,
    /// Whether it sits left of the lineage chips rather than right of them.
    pub left: bool,
}

/// The `buttons` of `defaults`, and of each owner and repo that lists its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ButtonLists {
    pub defaults: Vec<ButtonEntry>,
    pub owners: BTreeMap<String, Vec<ButtonEntry>>,
    pub repos: BTreeMap<String, Vec<ButtonEntry>>,
    /// Each owner's `button-layout`.
    pub layouts: BTreeMap<String, Value>,
}

fn button_entry(button: &Value) -> Option<ButtonEntry> {
    let text = |key: &str| button.get(key).and_then(Value::as_str);
    let kind = match (text("url"), text("run")) {
        (Some(_), _) => "url",
        (None, Some(_)) => "run",
        (None, None) => "status",
    };

    Some(ButtonEntry {
        id: text("id")?.to_owned(),
        label: text("label").unwrap_or_default().to_owned(),
        kind,
        status: text("status").is_some(),
        left: text("side") == Some("left"),
    })
}

fn listed_buttons(layer: &Value) -> Option<Vec<ButtonEntry>> {
    let buttons = layer.get("buttons")?.as_array()?;

    Some(buttons.iter().filter_map(button_entry).collect())
}

fn button_lists(layers: &RootLayers) -> ButtonLists {
    let named = |tables: [&Map<String, Value>; 2]| {
        tables
            .into_iter()
            .flatten()
            .filter_map(|(name, layer)| Some((name.clone(), listed_buttons(layer)?)))
            .collect::<BTreeMap<_, _>>()
    };

    ButtonLists {
        defaults: layers
            .defaults
            .as_ref()
            .and_then(|defaults| defaults.get("buttons")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(button_entry)
            .collect(),
        owners: named([&Map::new(), &layers.owners]),
        // a later table wins a name, as `config.yml`'s `repos` does over the app file's
        repos: named([&layers.app_repos, &layers.repos]),
        layouts: layers
            .owners
            .iter()
            .filter_map(|(owner, layer)| Some((owner.clone(), layer.get("button-layout")?.clone())))
            .collect(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoOverrides {
    pub name: String,
    pub settings: Vec<SettingEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingsReport {
    /// The `config.yml` the lines are in.
    pub file: String,
    /// Every section key, and every other key `config.yml` or the app sets.
    pub settings: Vec<SettingEntry>,
    /// What `repos.<name>` overrides in `config.yml` and the app file.
    pub repos: Vec<RepoOverrides>,
    pub buttons: ButtonLists,
}

/// One change as a frontend sends it. No `value` resets the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingChange {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

impl SettingChange {
    #[must_use]
    pub fn borrowed(&self) -> Change<'_> {
        Change {
            key: &self.key,
            repo: self.repo.as_deref(),
            value: self.value.as_ref(),
        }
    }
}

struct Files<'a> {
    text: String,
    raw: Value,
    app: Value,
    sections: &'a Registry,
}

impl Files<'_> {
    fn line(&self, repo: Option<&str>, key: &str) -> Option<usize> {
        let path: Vec<&str> = repo
            .iter()
            .flat_map(|name| ["repos", name])
            .chain(key.split('.'))
            .collect();

        locked_line(&self.text, &self.raw, &path)
    }

    fn entry(
        &self,
        key: String,
        value: Value,
        source: SettingSource,
        line: Option<usize>,
    ) -> SettingEntry {
        let head = key.split('.').next().unwrap_or_default();
        let section = self.sections.find(head);
        let per_repo = section.map_or_else(
            || {
                let spelled = key.strip_prefix("defaults.").unwrap_or(&key);
                let path: Vec<&str> = ["repos", "any"]
                    .into_iter()
                    .chain(spelled.split('.'))
                    .collect();

                unknown_key_problem(&path).is_none()
            },
            |found| found.scope() != Scope::Root,
        );
        let restart = section.map_or_else(
            || {
                AT_START.iter().any(|start| {
                    key.strip_prefix(start)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                })
            },
            |found| found.reload() == Reload::Restart,
        );

        SettingEntry {
            key,
            value,
            source,
            line,
            per_repo,
            restart,
        }
    }

    fn section_settings(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<SettingEntry> {
        if self.sections.names().is_empty() {
            return Vec::new();
        }

        let mut layers = layers_for(Some(&self.raw), None, None, None);
        layers.extend(self.sections.env_layers(env));
        let effective = self
            .sections
            .effective(&with_app(layers, Some(&self.app), None));
        let mut found = Vec::new();
        settable(effective.value(), "", &mut found);

        found
            .into_iter()
            .map(|(key, value)| {
                let mut inside = Vec::new();
                leaves(value, &key, &mut inside);
                let set_by = inside
                    .iter()
                    .filter_map(|(below, _)| effective.source_of(below))
                    .find(|source| !matches!(source, Source::Default))
                    .or_else(|| effective.source_of(&key));
                let (source, line) = match set_by {
                    None | Some(Source::Default) => (SettingSource::Default, None),
                    Some(Source::App | Source::AppRepo) => (SettingSource::App, None),
                    Some(Source::Env(_)) => (SettingSource::Env, None),
                    Some(Source::Root | Source::Owner(_) | Source::Repo(_) | Source::RepoFile) => {
                        (SettingSource::Config, self.line(None, &key))
                    }
                };

                self.entry(key, value.clone(), source, line)
            })
            .collect()
    }

    /// The keys outside every section. An unset one has no entry.
    fn other_settings(&self) -> Vec<SettingEntry> {
        let flat = |value: &Value| {
            let mut top = value.as_object().cloned().unwrap_or_default();
            top.retain(|key, _| {
                !GROUPS.contains(&key.as_str())
                    && !key.starts_with("x-")
                    && self.sections.find(key).is_none()
            });

            Value::Object(top)
        };
        let merged = overlay(Some(&flat(&self.app)), Some(&flat(&self.raw)));

        self.listed(None, merged.as_ref())
    }

    /// Each plain `check-queue` key no file sets, so the Settings screen shows what it is without one. Null has none.
    fn queue_defaults(&self, set: &[SettingEntry]) -> Vec<SettingEntry> {
        let defaults = default_config();

        CHECK_QUEUE_KEYS
            .iter()
            .filter_map(|name| {
                let plain = format!("check-queue.{name}");
                let key = format!("defaults.{plain}");
                let value = defaults
                    .get("checkQueue")
                    .and_then(|queue| queue.get(camel(name)))
                    .cloned()
                    .unwrap_or(Value::Null);
                let listed = set
                    .iter()
                    .any(|entry| entry.key == key || entry.key == plain);

                (!listed && !value.is_array() && !value.is_object())
                    .then(|| self.entry(key, value, SettingSource::Default, None))
            })
            .collect()
    }

    /// Each [`UNSET`] key no file sets.
    fn unset_settings<'a>(
        &'a self,
        set: &'a [SettingEntry],
    ) -> impl Iterator<Item = SettingEntry> + 'a {
        UNSET
            .iter()
            .filter(|(key, _)| {
                let plain = key.strip_prefix("defaults.").unwrap_or(key);

                !set.iter()
                    .any(|entry| at_or_under(&entry.key, key) || at_or_under(&entry.key, plain))
            })
            .map(|(key, value)| {
                let line = self.line(None, key);

                self.entry((*key).to_owned(), value(), SettingSource::Default, line)
            })
    }

    /// Each hook's switch no file sets: it is on.
    fn hook_defaults(&self, set: &[SettingEntry]) -> Vec<SettingEntry> {
        HOOK_NAMES
            .iter()
            .filter_map(|name| {
                let plain = format!("hooks.enabled.{name}");
                let key = format!("defaults.{plain}");
                let listed = set
                    .iter()
                    .any(|entry| entry.key == key || entry.key == plain);

                (!listed).then(|| self.entry(key, Value::Bool(true), SettingSource::Default, None))
            })
            .collect()
    }

    /// The comment mode, when no file sets it.
    fn comment_default(&self, set: &[SettingEntry]) -> Option<SettingEntry> {
        const KEY: &str = "defaults.comments.mode";
        let listed = set
            .iter()
            .any(|entry| entry.key == KEY || entry.key == "comments.mode");
        let value = default_mode(ob_channel::next_major());

        (!listed).then(|| self.entry(KEY.to_owned(), value.into(), SettingSource::Default, None))
    }

    /// Each `owners.<name>` hook and comment key, which a repo of that owner takes over every repo's.
    fn owner_keys(&self) -> Vec<SettingEntry> {
        let kept: Map<String, Value> = self
            .raw
            .get("owners")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, owner)| {
                let kept: Map<String, Value> = ["comments", "hooks"]
                    .into_iter()
                    .filter_map(|block| Some((block.to_owned(), owner.get(block)?.clone())))
                    .collect();

                (!kept.is_empty()).then(|| (name.clone(), Value::Object(kept)))
            })
            .collect();
        if kept.is_empty() {
            return Vec::new();
        }

        let owners = Value::Object(Map::from_iter([("owners".to_owned(), Value::Object(kept))]));

        self.listed(None, Some(&owners))
    }

    fn listed(&self, repo: Option<&str>, merged: Option<&Value>) -> Vec<SettingEntry> {
        let mut found = Vec::new();

        if let Some(value) =
            merged.filter(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        {
            settable(value, "", &mut found);
        }

        found
            .into_iter()
            .map(|(key, value)| {
                let line = self.line(repo, &key);
                let source = line.map_or(SettingSource::App, |_| SettingSource::Config);

                self.entry(key, value.clone(), source, line)
            })
            .collect()
    }

    fn repos(&self) -> Vec<RepoOverrides> {
        let tables =
            [&self.raw, &self.app].map(|value| value.get("repos").and_then(Value::as_object));
        let names: BTreeSet<&String> = tables
            .iter()
            .flatten()
            .flat_map(|table| table.keys())
            .collect();

        names
            .into_iter()
            .map(|name| {
                let [config, app] = tables.map(|table| table.and_then(|map| map.get(name)));

                RepoOverrides {
                    name: name.clone(),
                    settings: self.listed(Some(name), overlay(app, config).as_ref()),
                }
            })
            .filter(|repo| !repo.settings.is_empty())
            .collect()
    }
}

/// Reads `config.yml` at `root_config` and the app file beside it.
///
/// # Errors
/// A file that cannot be read, or a config that does not load.
pub fn read_settings(
    root_config: &Path,
    sections: &Registry,
    env: &dyn Fn(&str) -> Option<String>,
    vocabulary: Vocabulary,
) -> Result<SettingsReport, ConfigError> {
    // Refuse to list a config that would not load.
    let layers = load_root_layers(root_config, vocabulary)?;

    let file = root_config.display().to_string();
    let text = read_optional(root_config)
        .map_err(|err| ConfigError::Io(format!("{file}: {err}")))?
        .unwrap_or_default();
    let raw = parse_yaml(&text, ROOT_CONFIG_FILE)?;
    let app = read_app_settings(root_config)?.unwrap_or_else(|| Value::Object(Map::new()));
    let files = Files {
        text,
        raw,
        app,
        sections,
    };
    let mut settings = files.section_settings(env);
    settings.extend(files.other_settings());
    settings.extend(files.queue_defaults(&settings));
    settings.extend(files.hook_defaults(&settings));
    settings.extend(files.comment_default(&settings));
    settings.extend(files.owner_keys());
    let unset: Vec<_> = files.unset_settings(&settings).collect();
    settings.extend(unset);

    Ok(SettingsReport {
        file,
        settings,
        repos: files.repos(),
        buttons: button_lists(&layers),
    })
}
