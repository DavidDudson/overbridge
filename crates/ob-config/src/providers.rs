//! The `providers` map: which providers a config switches on or off, and whether the root or a repo file said so.

use std::collections::BTreeMap;

use crate::js::{Json, js_keys};
use crate::layering::overlay;
use crate::problems::Problems;
use crate::root::RootLayers;
use serde_json::Value;

const KEY: &str = "providers";

/// The `enabled` entries by who wrote them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderOverrides {
    pub root: BTreeMap<String, bool>,
    pub repo: BTreeMap<String, bool>,
}

fn enabled(map: Option<&Json>) -> BTreeMap<String, bool> {
    map.and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, entry)| Some((name.clone(), entry.get("enabled")?.as_bool()?)))
        .collect()
}

/// The root's entries are `defaults`, `owners.<owner>`, the app file's and then the root's `repos.<repo>`;
/// `repo_raw` is the repo's own parsed file.
#[must_use]
pub fn provider_overrides(
    repo_raw: Option<&Json>,
    repo: Option<&str>,
    layers: &RootLayers,
    owner: Option<&str>,
) -> ProviderOverrides {
    let owner = owner.map(str::to_lowercase);
    let root = [
        layers.defaults.as_ref().and_then(|layer| layer.get(KEY)),
        owner
            .as_deref()
            .and_then(|owner| layers.owners.get(owner)?.get(KEY)),
        repo.and_then(|repo| layers.app_repos.get(repo)?.get(KEY)),
        repo.and_then(|repo| layers.repos.get(repo)?.get(KEY)),
    ]
    .into_iter()
    .fold(None, |under, over| overlay(under.as_ref(), over));

    ProviderOverrides {
        root: enabled(root.as_ref()),
        repo: enabled(repo_raw.and_then(|raw| raw.get(KEY))),
    }
}

/// Names are not checked: `providers ls` reports one no build links.
pub(crate) fn check_providers(pred: &mut Problems, raw: &serde_json::Map<String, Value>) {
    let Some(value) = raw.get(KEY).filter(|value| !value.is_null()) else {
        return;
    };
    let Value::Object(map) = value else {
        pred.add(KEY, "expected a mapping of provider name to settings");

        return;
    };

    for name in js_keys(map) {
        let path = format!("{KEY}.{name}");

        match &map[name.as_str()] {
            Value::Null => {}
            Value::Object(entry) => {
                pred.unknown_keys(entry, &["enabled"], &path);

                if entry
                    .get("enabled")
                    .is_some_and(|enabled| !enabled.is_boolean() && !enabled.is_null())
                {
                    pred.add(&format!("{path}.enabled"), "expected true or false");
                }
            }
            Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
                pred.add(&path, "expected a mapping with enabled");
            }
        }
    }
}
