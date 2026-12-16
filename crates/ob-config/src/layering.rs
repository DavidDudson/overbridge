//! Layering: how the root `defaults`, `owners` and `repos` and a repo's own file merge into one config.

#![allow(
    clippy::indexing_slicing,
    reason = "these values are objects this module built or just matched, so a key it indexes exists"
)]

use crate::error::ConfigError;
use crate::js::{Json, Obj, is_extension_key, js_keys};
use crate::repo::{Options, validate_config};
use crate::root::RootLayers;
use serde_json::Value;

const IDES: &[&str] = &["vscode", "zed", "webstorm", "none"];
/// The check-queue keys only the root config sets: a repo file can never raise the root's limits.
const ROOT_ONLY_QUEUE_KEYS: &[&str] = &[
    "timeout-seconds",
    "heavy-timeout-seconds",
    "timeout-rules",
    "timeout-headroom",
    "max-timeout-seconds",
    "heavy-max-parallel",
    "heavy-threads",
    "heavy-memory-mb",
];

/// Lay `over` on `base`: mappings merge key by key, anything else (lists included) replaces, and a
/// `null` in `over` removes the key.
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

/// A layer whose `ide` names an editor, written as a name or a mapping with `name` and no `link`, gets
/// `{ name, link: null }`, so a plain name layers under a mapping that sets only `github`.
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

/// `raw` without the root-only `check-queue` keys. A `check-queue: null` goes too, since the overlay would drop the root's limits with it.
fn without_root_only_timeout(raw: Option<&Value>) -> Option<Value> {
    let Some(Value::Object(map)) = raw else {
        return raw.cloned();
    };

    match map.get("check-queue") {
        Some(Value::Null) => Some(Value::Object(
            js_keys(map)
                .into_iter()
                .filter(|k| *k != "check-queue")
                .map(|k| (k.clone(), map[k.as_str()].clone()))
                .collect(),
        )),
        Some(Value::Object(queue)) => {
            let kept: Obj = js_keys(queue)
                .into_iter()
                .filter(|k| !ROOT_ONLY_QUEUE_KEYS.contains(&k.as_str()))
                .map(|k| (k.clone(), queue[k.as_str()].clone()))
                .collect();
            let mut out = map.clone();
            out.insert("check-queue".into(), Value::Object(kept));

            Some(Value::Object(out))
        }
        _ => raw.cloned(),
    }
}

/// The config for `repo`: built-in defaults, then the root's top-level `x-` keys, then the root `defaults`, then the
/// root's `owners.<owner>`, then the repo's own file (`repo_raw`, parsed from `file`; none when there is no file), then
/// the root's `repos.<repo>`.
/// `owner` is the GitHub owner of the repo's remote; the caller reads it from `repos.toml`.
///
/// # Errors
/// [`ConfigError::Rejected`] with the TypeScript parser's text, or [`ConfigError::Defer`].
pub fn resolve_config(
    repo_raw: Option<&Json>,
    repo: Option<&str>,
    file: &str,
    layers: &RootLayers,
    owner: Option<&str>,
) -> Result<Json, ConfigError> {
    let repo_raw = repo_raw.filter(|r| !r.is_null());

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
        .and_then(|o| layers.owners.get(o).map(|l| (o, l)));
    let over = repo.and_then(|r| layers.repos.get(r).map(|l| (r, l)));
    let mut sources: Vec<String> = Vec::new();

    if layers.defaults.is_some() {
        sources.push(format!("{} (defaults)", layers.file));
    }

    if let Some((o, _)) = under {
        sources.push(format!("{} (owners.{o})", layers.file));
    }

    if repo_raw.is_some() {
        sources.push(file.to_owned());
    }

    if let Some((r, _)) = over {
        sources.push(format!("{} (repos.{r})", layers.file));
    }

    let label = if sources.is_empty() {
        file.to_owned()
    } else {
        sources.join(" + ")
    };
    // the root's top-level `x-` keys sit under `defaults`, so every layer above can override an extension's setting
    let extensions = layers.extensions.clone().map(Value::Object);
    let defaults = layers.defaults.clone().map(Value::Object);
    let base = ide_as_mapping(overlay(extensions.as_ref(), defaults.as_ref()));
    let owner_layer = ide_as_mapping(under.map(|(_, l)| l.clone()));
    let file_layer = ide_as_mapping(without_root_only_timeout(repo_raw));
    let top = ide_as_mapping(over.map(|(_, l)| l.clone()));
    let merged = overlay(
        overlay(
            overlay(base.as_ref(), owner_layer.as_ref()).as_ref(),
            file_layer.as_ref(),
        )
        .as_ref(),
        top.as_ref(),
    );
    let mut config = validate_config(
        merged.as_ref(),
        &label,
        Options {
            partial: false,
            root: true,
        },
    )?;

    // an unknown class name falls back to the default class, so a repo file naming a class this user's root lacks never blocks loading
    config["checkQueue"]["classes"] = layers.check_classes().clone();

    Ok(config)
}

fn camel(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut chars = key.chars().peekable();

    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('-', Some(next)) if next.is_ascii_lowercase() => {
                out.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => out.push(c),
        }
    }

    out
}

/// Look up a dotted key (`commands.test`, `project-management.name`, `review.local-dir`) in a resolved
/// config. Keys use the file's spelling. An `x-<name>` key reads an extension's settings as written.
/// None when the key is unset.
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
