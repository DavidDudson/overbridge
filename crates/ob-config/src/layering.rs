//! How the root `defaults`, `owners` and `repos` and a repo's own file merge into one config.

use crate::error::ConfigError;
use crate::js::{Json, Obj, is_extension_key, js_keys, put_in};
use crate::repo::{Options, validate_config};
use crate::root::RootLayers;
use serde_json::Value;

const IDES: &[&str] = &["vscode", "zed", "webstorm", "none"];
/// Only the root config sets these: a repo file can never raise the root's limits.
const ROOT_ONLY_QUEUE_KEYS: &[&str] = &[
    "timeout-seconds",
    "heavy-timeout-seconds",
    "timeout-rules",
    "timeout-headroom",
    "max-timeout-seconds",
    "heavy-max-parallel",
    "heavy-threads",
    "heavy-memory-mb",
    "heavy-memory-floor-mb",
    "job-budget",
    "heavy-skip-queue-seconds",
    "sccache",
];
/// Sections a repo file never sets: its copy is dropped before the layers merge.
const ROOT_FILE_SECTIONS: &[&str] = &["release", "schedules"];

/// The key `repos.<name>` takes besides a repo file's own: the root reads it, a repo's resolved config does not.
pub(crate) const AGENT_ROLES: &str = "agent-roles";

pub(crate) fn without_roles(layer: &Value) -> Value {
    let mut out = layer.clone();

    if let Some(map) = out.as_object_mut() {
        map.shift_remove(AGENT_ROLES);
    }

    out
}

fn without_root_file_sections(raw: Option<Value>) -> Option<Value> {
    let Some(Value::Object(mut map)) = raw else {
        return raw;
    };
    for name in ROOT_FILE_SECTIONS {
        map.shift_remove(*name);
    }

    Some(Value::Object(map))
}

/// Mappings merge key by key, anything else (lists included) replaces, and a `null` in `over` removes the key.
#[must_use]
pub fn overlay(base: Option<&Json>, over: Option<&Json>) -> Option<Json> {
    match over {
        None | Some(Value::Null) => base.cloned(),
        Some(over) => Some(merge(base, over)),
    }
}

fn merge(base: Option<&Value>, over: &Value) -> Value {
    let (Some(Value::Object(base)), Value::Object(over)) = (base, over) else {
        return over.clone();
    };
    let mut out: Obj = base.clone();

    for key in js_keys(over) {
        let value = &over[key.as_str()];

        if value.is_null() {
            out.shift_remove(key);
        } else {
            let merged = merge(out.get(key), value);
            out.insert(key.clone(), merged);
        }
    }

    Value::Object(out)
}

/// An `ide` name or `link`-less mapping becomes `{ name, link: null }`, so a plain name layers under a mapping that sets only `github`.
fn ide_as_mapping(layer: Option<Value>) -> Option<Value> {
    let Some(Value::Object(mut map)) = layer else {
        return layer;
    };

    match map.get("ide") {
        Some(Value::String(name)) if IDES.contains(&name.as_str()) => {
            let ide = serde_json::json!({ "name": name, "link": null });
            map.insert("ide".into(), ide);
        }
        Some(Value::Object(ide)) if ide.contains_key("name") && !ide.contains_key("link") => {
            let mut ide = ide.clone();
            ide.insert("link".into(), Value::Null);
            map.insert("ide".into(), Value::Object(ide));
        }
        _ => {}
    }

    Some(Value::Object(map))
}

/// A `check-queue: null` goes too, since the overlay would drop the root's limits with it.
fn without_root_only_timeout(raw: Option<&Value>) -> Option<Value> {
    let Some(Value::Object(map)) = raw else {
        return raw.cloned();
    };

    match map.get("check-queue") {
        Some(Value::Null) => Some(Value::Object(
            js_keys(map)
                .into_iter()
                .filter(|kind| *kind != "check-queue")
                .map(|kind| (kind.clone(), map[kind.as_str()].clone()))
                .collect(),
        )),
        Some(Value::Object(queue)) => {
            let kept: Obj = js_keys(queue)
                .into_iter()
                .filter(|kind| !ROOT_ONLY_QUEUE_KEYS.contains(&kind.as_str()))
                .map(|kind| (kind.clone(), queue[kind.as_str()].clone()))
                .collect();
            let mut out = map.clone();
            out.insert("check-queue".into(), Value::Object(kept));

            Some(Value::Object(out))
        }
        _ => raw.cloned(),
    }
}

/// Merges the layers of one repo's config, low to high.
///
/// Built-in defaults, then the root `defaults`, then `owners.<owner>`, then the repo's own file (`repo_raw`, parsed from
/// `file`; none when there is no file), then the app file's `repos.<repo>`, then the root's `repos.<repo>`.
///
/// `owner` is the GitHub owner of the repo's remote,
/// read by the caller from `repos.toml`.
///
/// # Errors
/// [`ConfigError::Rejected`] with the validation message, or [`ConfigError::Defer`].
pub fn resolve_config(
    repo_raw: Option<&Json>,
    repo: Option<&str>,
    file: &str,
    layers: &RootLayers,
    owner: Option<&str>,
) -> Result<Json, ConfigError> {
    let repo_raw = repo_raw.filter(|res| !res.is_null());

    if let Some(raw) = repo_raw {
        validate_config(
            Some(raw),
            file,
            Options {
                partial: true,
                root: false,
            },
        )?;
    }

    let owner = owner.map(str::to_lowercase);
    let under = owner
        .as_deref()
        .and_then(|other| layers.owners.get(other).map(|line| (other, line)));
    let over = repo.and_then(|res| layers.repos.get(res).map(|line| (res, line)));
    let app = repo.and_then(|res| layers.app_repos.get(res).map(|line| (res, line)));
    let mut sources: Vec<String> = Vec::new();

    if layers.defaults.is_some() {
        sources.push(format!("{} (defaults)", layers.file));
    }

    if let Some((other, _)) = under {
        sources.push(format!("{} (owners.{other})", layers.file));
    }

    if repo_raw.is_some() {
        sources.push(file.to_owned());
    }

    if let Some((res, _)) = app {
        sources.push(format!("{} (repos.{res})", crate::APP_SETTINGS_FILE));
    }

    if let Some((res, _)) = over {
        sources.push(format!("{} (repos.{res})", layers.file));
    }

    let label = if sources.is_empty() {
        file.to_owned()
    } else {
        sources.join(" + ")
    };
    let base = ide_as_mapping(layers.defaults.clone().map(Value::Object));
    let owner_layer = ide_as_mapping(under.map(|(_, line)| line.clone()));
    let file_layer = ide_as_mapping(without_root_file_sections(without_root_only_timeout(
        repo_raw,
    )));
    let app_layer = ide_as_mapping(app.map(|(_, line)| without_roles(line)));
    let top = ide_as_mapping(over.map(|(_, line)| without_roles(line)));
    let merged = [owner_layer, file_layer, app_layer, top]
        .iter()
        .fold(base, |under, over| overlay(under.as_ref(), over.as_ref()));
    let mut config = validate_config(
        merged.as_ref(),
        &label,
        Options {
            partial: false,
            root: true,
        },
    )?;

    // An unknown class name falls back to the default class, so a repo file naming a class this user's root lacks never blocks loading.
    put_in(
        &mut config,
        &["checkQueue", "classes"],
        layers.check_classes().clone(),
    );

    for &name in crate::sections::SECTION_NAMES {
        if let Some(value) = merged.as_ref().and_then(|map| map.get(name)) {
            put_in(&mut config, &[name], value.clone());
        }
    }

    Ok(config)
}

fn camel(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut chars = key.chars().peekable();

    while let Some(ch) = chars.next() {
        match (ch, chars.peek()) {
            ('-', Some(next)) if next.is_ascii_lowercase() => {
                out.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(ch),
        }
    }

    out
}

/// Keys (`commands.test`, `project-management.name`, `review.local-dir`) use the file's spelling. An `x-<name>` key reads an
/// extension's settings as written. None when the key is unset.
#[must_use]
pub fn get_config_value(config: &Json, key: &str) -> Option<Json> {
    let mut parts = key.split('.');
    let first = parts.next().unwrap_or_default();
    let extension = is_extension_key(first);
    let mut node = if extension {
        config.get("extensions")?.get(first)?
    } else {
        config.get(camel(first))?
    };

    for segment in parts {
        node = node.as_object()?.get(&if extension {
            segment.to_owned()
        } else {
            camel(segment)
        })?;
    }

    Some(node.clone())
}
