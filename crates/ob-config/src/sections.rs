//! Layering, provenance, validation and rendering over the sections `ob-section` describes. The `ob` binary hands in the list.
use std::collections::BTreeMap;
use std::fmt;

use ob_section::{Scope, Section, SectionError, SectionInfo};
use serde_json::{Map, Value};

use crate::set::parse_config_value;
use crate::validate::validate;

/// The [`Registry`] validates these top-level keys. `ob`'s `sections::all()` must list the same names (a test there checks it).
pub const SECTION_NAMES: &[&str] = &[
    "checkq",
    "warm",
    "life",
    "lsp",
    "state",
    "gui-views",
    "gui-chat",
    "screensaver",
    "stack",
    "sandbox",
    "armada",
    "automation",
    "release",
    "work",
    "private",
    "schedules",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Default,
    /// The top level of the app file.
    App,
    /// `repos.<name>` in the app file.
    AppRepo,
    Root,
    /// `owners.<owner>` in the root `config.yml`.
    Owner(String),
    /// `repos.<name>` in the root `config.yml`.
    Repo(String),
    RepoFile,
    /// An `OVERBRIDGE_<SECTION>_<KEY>` variable.
    Env(String),
}

impl Source {
    /// Whether a section of this scope may take a value from here.
    const fn may_set(&self, scope: Scope) -> bool {
        match scope {
            Scope::Repo => true,
            Scope::Root => matches!(self, Self::Default | Self::App | Self::Root | Self::Env(_)),
            Scope::RootPerRepo => !matches!(self, Self::RepoFile),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => out.write_str("default"),
            Self::App | Self::AppRepo => out.write_str("app"),
            Self::Root => out.write_str("root"),
            Self::Owner(name) => write!(out, "owner:{name}"),
            Self::Repo(name) => write!(out, "repo:{name}"),
            Self::RepoFile => out.write_str("repo-file"),
            Self::Env(var) => write!(out, "env:{var}"),
        }
    }
}

/// Layers are given low to high.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub source: Source,
    /// Section names are the keys.
    pub value: Value,
}

fn named_layer(root: Option<&Value>, table: &str, name: Option<&str>) -> Option<(String, Value)> {
    let key = name?;
    let found = root?.get(table)?.get(key)?;

    Some((key.to_owned(), found.clone()))
}

/// Low to high: root top level, owner, repo (both in the root file), repo file.
#[must_use]
pub fn layers_for(
    root: Option<&Value>,
    owner: Option<&str>,
    repo: Option<&str>,
    repo_file: Option<&Value>,
) -> Vec<Layer> {
    let mut out = Vec::new();

    if let Some(top) = root {
        out.push(Layer {
            source: Source::Root,
            value: top.clone(),
        });
    }

    if let Some((name, value)) = named_layer(root, "owners", owner) {
        out.push(Layer {
            source: Source::Owner(name),
            value,
        });
    }

    if let Some((name, value)) = named_layer(root, "repos", repo) {
        out.push(Layer {
            source: Source::Repo(name),
            value,
        });
    }

    if let Some(file) = repo_file {
        out.push(Layer {
            source: Source::RepoFile,
            value: file.clone(),
        });
    }

    out
}

/// `layers` with the app file's: its top level under them all, its `repos.<repo>` above the repo file, without the
/// keys the root file's `repos.<repo>` sets.
#[must_use]
pub fn with_app(layers: Vec<Layer>, app: Option<&Value>, repo: Option<&str>) -> Vec<Layer> {
    let top = app.cloned().map(|value| Layer {
        source: Source::App,
        value,
    });
    let fixed = layers
        .iter()
        .find(|layer| matches!(layer.source, Source::Repo(_)))
        .map(|layer| &layer.value);
    let own = named_layer(app, "repos", repo)
        .and_then(|(_, value)| match fixed {
            Some(fixed) => unfixed(value, fixed),
            None => Some(value),
        })
        .map(|value| Layer {
            source: Source::AppRepo,
            value,
        });
    let env = layers
        .iter()
        .position(|layer| matches!(layer.source, Source::Env(_)))
        .unwrap_or(layers.len());
    let mut under = layers;
    let over = under.split_off(env);

    top.into_iter()
        .chain(under)
        .chain(own)
        .chain(over)
        .collect()
}

/// `value` without what `fixed` sets; none when `fixed` covers all of it.
fn unfixed(value: Value, fixed: &Value) -> Option<Value> {
    match (value, fixed) {
        (Value::Object(map), Value::Object(fixed)) => Some(Value::Object(
            map.into_iter()
                .filter_map(|(key, value)| match fixed.get(&key) {
                    Some(over) => unfixed(value, over).map(|kept| (key, kept)),
                    None => Some((key, value)),
                })
                .collect(),
        )),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effective {
    value: Value,
    sources: BTreeMap<String, Source>,
}

impl Effective {
    /// One key per section, each holding every key.
    #[must_use]
    pub const fn value(&self) -> &Value {
        &self.value
    }

    /// `path` is dotted, such as `checkq.cache.failure-max-age`.
    #[must_use]
    pub fn source_of(&self, path: &str) -> Option<&Source> {
        self.sources.get(path)
    }

    /// One `path: value  # source` line per leaf, in section and key order. A list is one leaf.
    #[must_use]
    pub fn render_sources(&self) -> String {
        let mut found = Vec::new();
        leaves(&self.value, "", &mut found);

        let mut out = String::new();

        for (path, leaf) in found {
            let source = self
                .sources
                .get(&path)
                .map_or_else(|| "default".to_owned(), Source::to_string);

            out.push_str(&path);
            out.push_str(": ");
            out.push_str(&crate::render_value(leaf));
            out.push_str("  # ");
            out.push_str(&source);
            out.push('\n');
        }

        out
    }
}

pub(crate) fn leaves<'a>(value: &'a Value, path: &str, out: &mut Vec<(String, &'a Value)>) {
    if let Value::Object(map) = value
        && !map.is_empty()
    {
        for (key, child) in map {
            leaves(child, &dotted(path, key), out);
        }

        return;
    }

    out.push((path.to_owned(), value));
}

fn dotted(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

fn tag(value: &Value, path: &str, source: &Source, tags: &mut BTreeMap<String, Source>) {
    let mut found = Vec::new();
    leaves(value, path, &mut found);

    for (leaf, _) in found {
        tags.insert(leaf, source.clone());
    }
}

fn replace(
    target: &mut Value,
    path: &str,
    over: &Value,
    source: &Source,
    tags: &mut BTreeMap<String, Source>,
) {
    let below = format!("{path}.");
    tags.retain(|leaf, _| leaf != path && !leaf.starts_with(&below));
    *target = over.clone();
    tag(over, path, source, tags);
}

fn merge(
    target: &mut Value,
    path: &str,
    over: &Value,
    source: &Source,
    tags: &mut BTreeMap<String, Source>,
) {
    let (Value::Object(base), Value::Object(top)) = (&mut *target, over) else {
        replace(target, path, over, source, tags);

        return;
    };

    for (key, child) in top.iter().filter(|(_, child)| !child.is_null()) {
        let here = format!("{path}.{key}");

        if let Some(slot) = base.get_mut(key) {
            merge(slot, &here, child, source, tags);
        } else {
            base.insert(key.clone(), child.clone());
            tag(child, &here, source, tags);
        }
    }
}

fn effective_of(sections: &[SectionInfo], layers: &[Layer]) -> Effective {
    let mut out = Map::new();
    let mut sources = BTreeMap::new();

    for info in sections {
        let name = info.name();
        let mut section = info.defaults();
        tag(&section, name, &Source::Default, &mut sources);

        for layer in layers
            .iter()
            .filter(|layer| layer.source.may_set(info.scope()))
        {
            if let Some(over) = layer.value.get(name) {
                merge(&mut section, name, over, &layer.source, &mut sources);
            }
        }

        out.insert(name.to_owned(), section);
    }

    Effective {
        value: Value::Object(out),
        sources,
    }
}

fn section_problems(info: &SectionInfo, layer: &Layer) -> Vec<String> {
    let here = info.name();
    let Some(found) = layer.value.get(here).filter(|value| !value.is_null()) else {
        return Vec::new();
    };

    if !layer.source.may_set(info.scope()) {
        return vec![format!(
            "{here}: only the root config.yml sets this section. It is ignored in {}",
            layer.source
        )];
    }

    if !found.is_object() {
        return vec![format!("{here}: expected a mapping")];
    }

    let mut found_problems = Vec::new();
    validate(&info.schema(), found, here, &mut found_problems);

    found_problems
        .into_iter()
        .map(|line| format!("{line} ({})", layer.source))
        .collect()
}

fn env_word(path: &str) -> String {
    path.chars()
        .map(|ch| {
            if ch == '-' || ch == '.' {
                '_'
            } else {
                ch.to_ascii_uppercase()
            }
        })
        .collect()
}

fn nested(path: &str, leaf: Value) -> Value {
    path.rsplit('.').fold(leaf, |inner, key| {
        Value::Object(Map::from_iter([(key.to_owned(), inner)]))
    })
}

fn env_layers_of(info: &SectionInfo, get: &dyn Fn(&str) -> Option<String>) -> Vec<Layer> {
    let defaults = info.defaults();
    let mut found = Vec::new();
    leaves(&defaults, "", &mut found);

    found
        .into_iter()
        .filter(|(_, default)| !matches!(default, Value::Array(_) | Value::Object(_)))
        .filter_map(|(path, _)| {
            let var = format!("OVERBRIDGE_{}_{}", env_word(info.name()), env_word(&path));
            let text = get(&var).filter(|text| !text.is_empty())?;
            let value = nested(info.name(), nested(&path, parse_config_value(&text)));

            Some(Layer {
                source: Source::Env(var),
                value,
            })
        })
        .collect()
}

fn schema_of(info: &SectionInfo) -> Value {
    let mut schema = info.schema();

    if let Value::Object(map) = &mut schema {
        map.insert(
            "x-reload".into(),
            format!("{:?}", info.reload()).to_lowercase().into(),
        );
        map.insert(
            "x-scope".into(),
            format!("{:?}", info.scope()).to_lowercase().into(),
        );
    }

    schema
}

/// Handed in by the binary that links the sections.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    sections: Vec<SectionInfo>,
}

impl Registry {
    #[must_use]
    pub fn new(sections: &[SectionInfo]) -> Self {
        Self {
            sections: sections.to_vec(),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    #[must_use]
    pub fn find(&self, name: &str) -> Option<&SectionInfo> {
        self.sections.iter().find(|info| info.name() == name)
    }

    /// In registration order.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.sections.iter().map(SectionInfo::name).collect()
    }

    #[must_use]
    pub fn effective(&self, layers: &[Layer]) -> Effective {
        effective_of(&self.sections, layers)
    }

    /// Unknown keys (with a did-you-mean), wrong types, bad units, and a root-only section set from a repo layer.
    #[must_use]
    pub fn problems(&self, layers: &[Layer]) -> Vec<String> {
        layers
            .iter()
            .flat_map(|layer| {
                self.sections
                    .iter()
                    .flat_map(move |info| section_problems(info, layer))
            })
            .collect()
    }

    /// Every scalar key of an opted-in section whose `OVERBRIDGE_<SECTION>_<KEY>` variable (`-` and `.` as `_`, upper case) is set and not empty.
    #[must_use]
    pub fn env_layers(&self, get: &dyn Fn(&str) -> Option<String>) -> Vec<Layer> {
        self.sections
            .iter()
            .filter(|info| info.env())
            .flat_map(|info| env_layers_of(info, get))
            .collect()
    }

    /// Each section carries `x-reload` and `x-scope`. Checked in as `config.sections.schema.json`.
    #[must_use]
    pub fn schema_fragment(&self) -> Value {
        let props: Map<String, Value> = self
            .sections
            .iter()
            .map(|info| (info.name().to_owned(), schema_of(info)))
            .collect();

        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "overbridge config sections",
            "description": "Generated from the section structs by `overbridge config schema`. Do not edit. Each top-level key is one crate's section.",
            "type": "object",
            "properties": Value::Object(props),
        })
    }

    pub(crate) fn documented(&self) -> Vec<(&'static str, Value, Value)> {
        let fragment = self.schema_fragment();
        let defaults = self.effective(&[]);

        self.names()
            .into_iter()
            .map(|name| {
                let schema = fragment
                    .get("properties")
                    .and_then(|all| all.get(name))
                    .cloned()
                    .unwrap_or(Value::Null);

                (
                    name,
                    schema,
                    defaults.value().get(name).cloned().unwrap_or(Value::Null),
                )
            })
            .collect()
    }
}

/// The section's defaults with each layer merged over them.
///
/// # Errors
/// A layer's value does not fit the section (an unknown key, a wrong type, a bad unit).
pub fn load<S: Section>(layers: &[Layer]) -> Result<S, SectionError> {
    let effective = effective_of(&[SectionInfo::of::<S>()], layers);

    S::load(effective.value())
}
