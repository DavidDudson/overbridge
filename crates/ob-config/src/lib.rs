//! Config for overbridge: the root `config.yml`, a repo's `overbridge.yml`, and how they layer.
//!
//! This is the port of the deleted TypeScript parser (`src/project-config.ts` keeps only the types and defaults). Values stay JSON (`serde_json::Value`) in the shape the TypeScript
//! side produces, so a resolved config compares equal with the TS one and `config get` can walk it by key.
//! `test/fixtures/config-corpus.json` (frozen from the TypeScript parser, edited by hand) holds the TS outcome of every corpus
//! case; `tests/corpus.rs` replays it and requires the same config or the same error text.
//!
//! One thing is not judged here: a regular expression the `regex` crate rejects, which the JS engine may accept
//! (look-around) or reject with its own wording. It returns [`ConfigError::Defer`] and the caller falls back to the TypeScript parser.

mod bindings;
mod error;
mod gates;
mod js;
mod layering;
mod problems;
mod repo;
mod repo_apps;
mod repo_browser;
mod repo_buttons;
mod root;
mod root_classes;
mod root_logs;
mod root_request;
mod schema;
mod sections;
mod sections_docs;
mod set;
mod validate;

pub use bindings::{binding_conflicts, new_conflicts};
pub use error::ConfigError;
pub use gates::{gate_lookup, registry};
pub use js::Json;
pub use layering::{get_config_value, overlay, resolve_config};
pub use ob_section::SectionInfo;
pub use repo::{Options, validate_config};
pub use root::{RootLayers, root_layers_from};
pub use schema::unknown_key_problem;
pub use sections::{
    Effective, Layer, Registry, SECTION_NAMES, Source, layers_for, load as load_section,
};
pub use sections_docs::{example_yaml, reference_markdown};
pub use set::{SetError, parse_config_value, render_value, set_yaml_value};

use std::path::Path;

/// The file name of a repo's own config.
pub const CONFIG_FILE: &str = "overbridge.yml";
/// The file name of the root config.
pub const ROOT_CONFIG_FILE: &str = "config.yml";

/// Parse YAML text; `file` names it in the error. An empty document is `null`.
///
/// # Errors
/// [`ConfigError::Yaml`] when the text is not YAML a config can use.
pub fn parse_yaml(text: &str, file: &str) -> Result<Json, ConfigError> {
    js::parse_yaml(text).map_err(|err| match err {
        js::YamlFault::Invalid(why) => ConfigError::Yaml(format!("{file}: invalid YAML: {why}")),
        js::YamlFault::Quirk(why) => ConfigError::Defer(why.to_owned()),
    })
}

/// Parse YAML text and validate it as one whole repo config, with no root layers.
///
/// # Errors
/// The YAML or validation error, or a [`ConfigError::Defer`].
pub fn parse_config(text: &str, file: &str) -> Result<Json, ConfigError> {
    validate_config(Some(&parse_yaml(text, file)?), file, Options::default())
}

/// Read and check the root config at `path`. A missing file has no layers.
///
/// # Errors
/// An unreadable file, bad YAML, or an invalid config.
pub fn load_root_layers(path: &Path) -> Result<RootLayers, ConfigError> {
    let file = path.display().to_string();
    let raw = read_optional(path)?
        .map(|text| parse_yaml(&text, &file))
        .transpose()?;

    root_layers_from(raw.as_ref(), &file)
}

/// Load a repo config file with the root layers applied. A missing file means the root layers alone.
///
/// # Errors
/// An unreadable file, bad YAML, or an invalid config.
pub fn load_config_file(
    path: &Path,
    repo: Option<&str>,
    layers: &RootLayers,
    owner: Option<&str>,
) -> Result<Json, ConfigError> {
    let file = path.display().to_string();
    let raw = read_optional(path)?
        .map(|text| parse_yaml(&text, &file))
        .transpose()?;

    resolve_config(raw.as_ref(), repo, &file, layers, owner)
}

fn read_optional(path: &Path) -> Result<Option<String>, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(ConfigError::Io(format!("{}: {err}", path.display()))),
    }
}
