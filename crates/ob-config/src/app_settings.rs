//! `app-settings.json`: what the Settings screen saves. It sits under `config.yml`, which wins key by key, except
//! that its `repos.<name>` also sits above the repo's own `overbridge.yml`.
//!
//! The app owns the file, so a save rewrites it whole. It takes the keys `config.yml` takes, except `owners`.

use ob_shellview::Vocabulary;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use serde_json::{Map, Value};

use crate::error::ConfigError;
use crate::js::Json;
use crate::layering::{get_config_value, overlay};
use crate::root::{RootLayers, root_layers_from};
use crate::schema::unknown_key_problem;
use crate::sections::{Registry, layers_for, with_app};
use crate::set::{SetError, key_line_of};
use crate::{ROOT_CONFIG_FILE, new_conflicts, parse_yaml};

pub const APP_SETTINGS_FILE: &str = "app-settings.json";

/// The app file beside a root `config.yml`.
#[must_use]
pub fn app_settings_file(root_config: &Path) -> PathBuf {
    root_config.with_file_name(APP_SETTINGS_FILE)
}

pub(crate) fn read_optional(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Where `app` holds anything under `hooks` but its on and off switches: the app never introduces a command to run.
fn hook_command(app: &Map<String, Value>) -> Option<String> {
    let defaults = app
        .get("defaults")
        .and_then(Value::as_object)
        .map(|table| ("defaults.".to_owned(), table));
    let repos = app
        .get("repos")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, table)| Some((format!("repos.{name}."), table.as_object()?)));

    std::iter::once((String::new(), app))
        .chain(defaults)
        .chain(repos)
        .find_map(|(above, table)| {
            let hooks = table.get("hooks")?;
            let Some(map) = hooks.as_object() else {
                return Some(format!("{above}hooks"));
            };

            map.keys()
                .find(|key| key.as_str() != "enabled")
                .map(|key| format!("{above}hooks.{key}"))
        })
}

fn checked(value: Json, file: &str) -> Result<Option<Json>, ConfigError> {
    match value {
        Value::Null => Ok(None),
        Value::Object(map) if map.contains_key("owners") => Err(ConfigError::Rejected(format!(
            "{file}: owners: only {ROOT_CONFIG_FILE} sets this"
        ))),
        Value::Object(map) if map.contains_key("editor") => Err(ConfigError::Rejected(format!(
            "{file}: editor: only {ROOT_CONFIG_FILE} sets this"
        ))),
        Value::Object(map) => {
            if let Some(path) = hook_command(&map) {
                return Err(ConfigError::Rejected(format!(
                    "{file}: {path}: only {ROOT_CONFIG_FILE} sets a hook's command"
                )));
            }

            Ok(Some(Value::Object(map)))
        }
        Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => Err(
            ConfigError::Rejected(format!("{file}: expected a mapping at the top level")),
        ),
    }
}

/// The app file beside `root_config`; none when it is missing or empty.
///
/// # Errors
/// An unreadable file, bad YAML, or something it may not hold.
pub fn read_app_settings(root_config: &Path) -> Result<Option<Json>, ConfigError> {
    let path = app_settings_file(root_config);
    let file = path.display().to_string();
    let Some(text) =
        read_optional(&path).map_err(|err| ConfigError::Io(format!("{file}: {err}")))?
    else {
        return Ok(None);
    };

    checked(parse_yaml(&text, &file)?, &file)
}

/// The root layers of `config.yml` (parsed as `raw`) with `app` under them.
pub(crate) fn layered(
    raw: Option<&Json>,
    app: &Json,
    file: &str,
    vocabulary: Vocabulary,
) -> Result<RootLayers, ConfigError> {
    let own = root_layers_from(raw, file, vocabulary)?;
    let merged = overlay(Some(app), raw);
    let label = format!("{file} + {APP_SETTINGS_FILE}");
    let mut layers = root_layers_from(merged.as_ref(), &label, vocabulary)?;
    file.clone_into(&mut layers.file);
    layers.repos = own.repos;
    layers.app_repos = app
        .get("repos")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    Ok(layers)
}

/// The text of the root config for callers that parse it themselves.
///
/// It is `config.yml` as written when there is no app file that loads, else both merged, as JSON. A broken app file is
/// `load_root_layers`' to report.
///
/// # Errors
/// As `std::fs::read_to_string`, when `config.yml` cannot be read and no app file stands in.
pub fn read_root_text(root_config: &Path) -> std::io::Result<String> {
    let text = read_optional(root_config)?;
    let Some(app) = read_app_settings(root_config).ok().flatten() else {
        return text.ok_or_else(|| std::io::ErrorKind::NotFound.into());
    };
    let Some(text) = text else {
        return Ok(app.to_string());
    };

    // A config.yml that does not parse goes to the caller as written, so it reports the fault.
    Ok(parse_yaml(&text, ROOT_CONFIG_FILE)
        .ok()
        .and_then(|raw| overlay(Some(&app), Some(&raw)))
        .map_or(text, |merged| merged.to_string()))
}

/// Where a setting's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Set in `config.yml` at this 1-based line: the app cannot change it.
    ConfigYml {
        line: usize,
    },
    App,
    RepoFile,
    Default,
}

/// The setting asked about: a dotted key as a repo file spells it, and the repo it is for, if any.
#[derive(Debug, Clone, Copy, Default)]
pub struct Setting<'a> {
    pub key: &'a str,
    pub repo: Option<&'a str>,
    /// The repo's GitHub owner.
    pub owner: Option<&'a str>,
}

/// The line of `config.yml` that fixes `path`: one that sets it, or sets a non-mapping on the way to it.
pub(crate) fn fixed_line(text: &str, raw: &Value, path: &[&str]) -> Option<usize> {
    let mut node = raw;

    for (depth, part) in path.iter().enumerate() {
        let Some(map) = node.as_object() else {
            return key_line_of(text, path.get(..depth)?);
        };

        node = map.get(*part)?;
    }

    key_line_of(text, path)
}

fn has(raw: Option<&Value>, path: &[&str]) -> bool {
    path.iter()
        .try_fold(raw, |node, part| node.map(|map| map.get(*part)))
        .flatten()
        .is_some()
}

/// Which layer gives `setting` its value.
///
/// # Errors
/// A file that cannot be read or parsed.
pub fn setting_origin(
    root_config: &Path,
    repo_file: Option<&Path>,
    setting: Setting<'_>,
) -> Result<Origin, ConfigError> {
    let parse = |path: &Path| -> Result<(String, Value), ConfigError> {
        let file = path.display().to_string();
        let text = read_optional(path)
            .map_err(|err| ConfigError::Io(format!("{file}: {err}")))?
            .unwrap_or_default();
        let raw = parse_yaml(&text, &file)?;

        Ok((text, raw))
    };
    let (text, root) = parse(root_config)?;
    let app = read_app_settings(root_config)?;
    let own = repo_file.map(parse).transpose()?.map(|(_, raw)| raw);
    let spelled = setting.key.strip_prefix("defaults.").unwrap_or(setting.key);
    let key: Vec<&str> = spelled.split('.').collect();
    let repo_path = setting
        .repo
        .map(|name| [["repos", name].as_slice(), &key].concat());
    let owner_path = setting
        .owner
        .map(|name| [["owners", name].as_slice(), &key].concat());
    let defaults: Vec<&str> = std::iter::once("defaults")
        .chain(key.iter().copied())
        .collect();
    let config_line =
        |path: &[&str]| fixed_line(&text, &root, path).map(|line| Origin::ConfigYml { line });

    if let Some(path) = repo_path {
        if let Some(found) = config_line(&path) {
            return Ok(found);
        }

        if has(app.as_ref(), &path) {
            return Ok(Origin::App);
        }

        if has(own.as_ref(), &key) {
            return Ok(Origin::RepoFile);
        }
    }

    let found = owner_path
        .as_deref()
        .and_then(config_line)
        .or_else(|| config_line(&defaults))
        .or_else(|| config_line(&key));

    Ok(found.unwrap_or_else(|| {
        if has(app.as_ref(), &defaults) || has(app.as_ref(), &key) {
            Origin::App
        } else {
            Origin::Default
        }
    }))
}

fn put(node: &mut Value, path: &[&str], value: Option<&Value>) {
    let Some((head, rest)) = path.split_first() else {
        return;
    };

    if !node.is_object() {
        *node = Value::Object(Map::new());
    }

    let Value::Object(map) = node else { return };

    match (rest.is_empty(), value) {
        (true, Some(value)) => {
            map.insert((*head).to_owned(), value.clone());
        }
        (true, None) => {
            map.shift_remove(*head);
        }
        (false, None) if !map.contains_key(*head) => {}
        (false, _) => {
            let child = map.entry(*head).or_insert(Value::Null);
            put(child, rest, value);

            if child.as_object().is_some_and(Map::is_empty) {
                map.shift_remove(*head);
            }
        }
    }
}

/// Refuses an app file that would not load over `raw`, or that adds a binding clash or a bad section value.
fn validate(
    raw: Option<&Json>,
    before: &Json,
    after: &Json,
    (sections, vocabulary): (&Registry, Vocabulary),
) -> Result<(), SetError> {
    let Some(app) = checked(after.clone(), APP_SETTINGS_FILE).map_err(|error| said(&error))? else {
        return Ok(());
    };
    let layers = layered(raw, &app, ROOT_CONFIG_FILE, vocabulary).map_err(|error| said(&error))?;
    let had = layered(raw, before, ROOT_CONFIG_FILE, vocabulary)
        .ok()
        .and_then(|layers| get_config_value(layers.to_json(), "bindings"));
    let repos = app.get("repos").and_then(Value::as_object);
    let problems: Vec<String> = std::iter::once(None)
        .chain(
            repos
                .into_iter()
                .flat_map(Map::keys)
                .map(|name| Some(name.as_str())),
        )
        .flat_map(|repo| {
            sections.problems(&with_app(
                layers_for(None, None, None, None),
                Some(&app),
                repo,
            ))
        })
        .chain(new_conflicts(
            had.as_ref(),
            layers.to_json().get("bindings"),
        ))
        .collect();

    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n").into())
    }
}

fn said(error: &ConfigError) -> SetError {
    error.to_string().into()
}

/// One change to the app file: a dotted key as `config set` takes it (under `repos.<repo>` when `repo` is given), set to
/// `value`, or reset when that is none.
#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub key: &'a str,
    pub repo: Option<&'a str>,
    pub value: Option<&'a Value>,
}

/// `config.yml` as text and as parsed, and the path each change writes.
struct Checked<'a> {
    raw: Json,
    writes: Vec<(Vec<&'a str>, Option<&'a Value>)>,
}

/// The `config.yml` line that sets `path`, outside `repos` with or without its `defaults` spelling.
pub(crate) fn locked_line(text: &str, raw: &Json, path: &[&str]) -> Option<usize> {
    let other = match path {
        ["repos", ..] => return fixed_line(text, raw, path),
        ["defaults", rest @ ..] => rest.to_vec(),
        _ => [&["defaults"], path].concat(),
    };

    fixed_line(text, raw, path).or_else(|| fixed_line(text, raw, &other))
}

/// Refuses a change to an unknown key, or one that `config.yml` already sets.
fn checked_changes<'a>(
    root_config: &Path,
    changes: &[Change<'a>],
) -> Result<Checked<'a>, SetError> {
    let text = read_optional(root_config)
        .map_err(|err| SetError::from(format!("{}: {err}", root_config.display())))?
        .unwrap_or_default();
    let raw = parse_yaml(&text, ROOT_CONFIG_FILE).map_err(|error| said(&error))?;
    let writes = changes
        .iter()
        .map(|change| {
            let path: Vec<&str> = change
                .repo
                .iter()
                .flat_map(|repo| ["repos", repo])
                .chain(change.key.split('.'))
                .collect();
            let shown = path.join(".");

            if let Some(problem) = unknown_key_problem(&path) {
                return Err(format!("{shown}: {problem}").into());
            }

            if change.value.is_some()
                && let Some(line) = locked_line(&text, &raw, &path)
            {
                return Err(SetError::from(format!(
                    "{shown}: locked, {ROOT_CONFIG_FILE}:{line} sets it"
                )));
            }

            Ok((path, change.value))
        })
        .collect::<Result<_, SetError>>()?;

    Ok(Checked { raw, writes })
}

impl Checked<'_> {
    fn apply(&self, held: &mut Value, known: (&Registry, Vocabulary)) -> Result<(), SetError> {
        let before = held.clone();

        for (path, value) in &self.writes {
            put(held, path, *value);
        }

        validate(Some(&self.raw), &before, held, known)
    }
}

/// Whether [`save_settings`] would take `changes`. Writes nothing.
///
/// # Errors
/// As [`save_settings`].
pub fn check_settings(
    root_config: &Path,
    (sections, vocabulary): (&Registry, Vocabulary),
    changes: &[Change<'_>],
) -> Result<(), SetError> {
    let checked = checked_changes(root_config, changes)?;
    let mut held = read_app_settings(root_config)
        .map_err(|error| said(&error))?
        .unwrap_or_else(|| Value::Object(Map::new()));

    checked.apply(&mut held, (sections, vocabulary))
}

/// Writes all of `changes` to the app file beside `root_config`, atomically. `config.yml` is never written.
///
/// # Errors
/// An unknown key, a key `config.yml` already sets, values that would not load, or a file that cannot be read or
/// written. Nothing is written then.
pub fn save_settings(
    root_config: &Path,
    (sections, vocabulary): (&Registry, Vocabulary),
    changes: &[Change<'_>],
) -> Result<(), SetError> {
    let checked = checked_changes(root_config, changes)?;
    let file = app_settings_file(root_config);
    let lock = file.with_extension("lock");

    update_json(
        &file,
        (&lock, LockPolicy::default()),
        &SystemPace,
        || Value::Object(Map::new()),
        |held: &mut Value| checked.apply(held, (sections, vocabulary)),
    )
    .map_err(|error| match error {
        UpdateError::Aborted(refused) => refused,
        UpdateError::Fs(fault) => format!("{}: {fault}", file.display()).into(),
    })
}

/// [`save_settings`] for one change.
///
/// # Errors
/// As [`save_settings`].
pub fn save_setting(
    root_config: &Path,
    (sections, vocabulary): (&Registry, Vocabulary),
    change: Change<'_>,
) -> Result<(), SetError> {
    save_settings(root_config, (sections, vocabulary), &[change])
}

#[cfg(test)]
#[path = "app_settings_tests.rs"]
mod tests;
