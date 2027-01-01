//! Config for overbridge: the root `config.yml`, a repo's `overbridge.yml`, and how they layer.
//!
//! Values stay JSON (`serde_json::Value`), camelCase with key order kept, and `config get` walks it by key.
//! `test/fixtures/config-corpus.json` holds the expected config or error text of every case; `tests/corpus.rs` replays it.
//!
//! A regular expression the `regex` crate rejects is not judged: a JS engine may accept it (look-around) or reject
//! it with its own wording. It returns [`ConfigError::Defer`], and `ob config` refuses the file ("cannot judge this config").

mod app_settings;
mod approvals;
mod bindings;
mod close_fully;
mod comments;
mod commit_style;
mod dead;
mod error;
mod gates;
mod item;
mod jira_cli;
mod js;
mod layering;
mod local_review;
mod pr_open;
mod problems;
mod providers;
mod repo;
mod repo_apps;
mod repo_browser;
mod repo_buttons;
mod risk;
mod root;
mod root_classes;
mod root_logs;
mod root_request;
mod schema;
mod sections;
mod sections_docs;
mod set;
mod settings;
mod validate;
mod window_keys;

pub use app_settings::{
    APP_SETTINGS_FILE, Change, Origin, Setting, app_settings_file, check_settings,
    read_app_settings, read_root_text, save_setting, save_settings, setting_origin,
};
pub use approvals::{APPROVAL_KINDS, Approvals};
pub use bindings::{binding_conflicts, key_owner, new_conflicts};
pub use close_fully::{CloseFully, CloseSource, close_fully, explicit_close_fully};
pub use comments::{COMMENT_PROPOSE, COMMENT_REFUSAL, CommentMode, comment_mode};
pub use commit_style::CommitStyle;
pub use dead::dead_keys;
pub use error::ConfigError;
pub use gates::{gate_flags, gate_lookup, has_repos, registry};
pub use item::{Tracker, is_owner_repo, is_tracker_name, item_id_of, template_fits, tracker};
pub use jira_cli::{JiraAccount, jira_account};
pub use js::Json;
pub use layering::{get_config_value, overlay, resolve_config};
pub use local_review::{local_review, needs_local_review, repo_roles_path, wants_repo_role};
pub use ob_ids::is_jira_project;
pub use ob_section::SectionInfo;
pub use pr_open::{PrOpen, auto_merge_slugs, pr_open};
pub use providers::{ProviderOverrides, provider_overrides};
pub use repo::{Options, validate_config};
pub use risk::{
    AUTO_MERGE, AUTOMERGE, COMMENTS_MODE, LOCAL_REVIEW, LOOP_APPROVE, Overrides, PR_OPEN,
    RISK_SETTINGS, RiskRow, RiskSetting, SHIP_PR, inherited, risk_rows, risk_setting, risk_word,
};
pub use root::{EFFORTS, RootLayers, root_layers_from};
pub use schema::unknown_key_problem;
pub use sections::{
    Effective, Layer, Registry, SECTION_NAMES, Source, layers_for, load as load_section, with_app,
};
pub use sections_docs::{example_yaml, reference_markdown};
pub use set::{SetError, parse_config_value, render_value, set_yaml_value};
pub use settings::{
    ButtonEntry, ButtonLists, RepoOverrides, SettingChange, SettingEntry, SettingSource,
    SettingsReport, read_settings,
};
pub use window_keys::is_window_chord;

use ob_shellview::Vocabulary;
use std::path::Path;

pub const CONFIG_FILE: &str = "overbridge.yml";
pub const ROOT_CONFIG_FILE: &str = "config.yml";

/// `file` names the text in errors. An empty document is `null`.
///
/// # Errors
/// [`ConfigError::Yaml`] when the text is not YAML a config can use.
pub fn parse_yaml(text: &str, file: &str) -> Result<Json, ConfigError> {
    js::parse_yaml(text).map_err(|err| match err {
        js::YamlFault::Invalid(why) => ConfigError::Yaml(format!("{file}: invalid YAML: {why}")),
        js::YamlFault::Quirk(why) => ConfigError::Defer(why.to_owned()),
    })
}

/// One whole repo config, with no root layers.
///
/// # Errors
/// The YAML or validation error, or a [`ConfigError::Defer`].
pub fn parse_config(text: &str, file: &str) -> Result<Json, ConfigError> {
    validate_config(Some(&parse_yaml(text, file)?), file, Options::default())
}

/// A missing file has no layers. The app file beside it ([`APP_SETTINGS_FILE`]) sits under it.
///
/// # Errors
/// An unreadable file, bad YAML, or an invalid config.
pub fn load_root_layers(path: &Path, vocabulary: Vocabulary) -> Result<RootLayers, ConfigError> {
    let file = path.display().to_string();
    let raw = read_optional(path)?
        .map(|text| parse_yaml(&text, &file))
        .transpose()?;

    root_layers_beside_app(raw.as_ref(), path, vocabulary)
}

/// The root `config.yml` as written, over the app file beside it. A crate section is read from this:
/// [`RootLayers::to_json`] holds none.
///
/// # Errors
/// A config that cannot be read or parsed.
pub fn load_root_raw(path: &Path) -> Result<Json, ConfigError> {
    let text = match read_root_text(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Json::Null),
        Err(error) => {
            return Err(ConfigError::Rejected(format!(
                "{}: {error}",
                path.display()
            )));
        }
    };

    parse_yaml(&text, &path.display().to_string())
}

/// The root layers of `config.yml` at `path`, parsed as `raw`, with the app file beside it under them.
///
/// # Errors
/// A config or app file that does not load.
pub fn root_layers_beside_app(
    raw: Option<&Json>,
    path: &Path,
    vocabulary: Vocabulary,
) -> Result<RootLayers, ConfigError> {
    let file = path.display().to_string();

    read_app_settings(path)?.map_or_else(
        || root_layers_from(raw, &file, vocabulary),
        |app| app_settings::layered(raw, &app, &file, vocabulary),
    )
}

/// A missing file means the root layers alone.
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
