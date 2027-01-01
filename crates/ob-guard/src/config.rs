//! The guard's view of the root config.
//!
//! Parsed from the root `config.yml` by `ob-config`.

use std::path::Path;

use ob_provider::Registry;
use serde_json::Value;

use crate::tools::{BrowserMcp, NativeMode};

/// A `guard.deny` rule; the pattern is a JavaScript regex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deny {
    pub regex: String,
    pub flags: String,
    pub reason: String,
}

/// `guard.lone-poll`: what happens to a model `Poll` sent in a reply of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LonePoll {
    #[default]
    Off,
    /// Count what `Refuse` would refuse.
    Record,
    Refuse,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub read_paths: Vec<String>,
    /// `guard.local-dirs`.
    pub local_dirs: Vec<String>,
    /// Only `false` turns the exception off.
    pub read_root_config: Option<bool>,
    pub deny: Vec<Deny>,
    pub require_check: Vec<String>,
    pub require_check_scripts: Vec<String>,
    /// `check-wake.enabled`.
    pub check_wake: bool,
    /// `gh-bulk.nudge`.
    pub gh_nudge: bool,
    /// `native-tools.mode`.
    pub native: NativeMode,
    /// `native-tools.allow`.
    pub native_allow: Vec<String>,
    /// `gh-bulk.window-seconds`, in ms.
    pub gh_window_ms: u64,
    /// `guard.browser-mcp`.
    pub browser_mcp: BrowserMcp,
    /// `guard.lone-poll`.
    pub lone_poll: LonePoll,
}

/// The guard config: the root config at `config`, parsed by `ob-config`.
///
/// # Errors
/// The root config is invalid or unreadable. The caller blocks: the guard fails closed.
pub fn load(config: &Path, providers: Registry) -> Result<Config, LoadError> {
    let layers = ob_config::load_root_layers(config, providers.vocabulary())?
        .with_require_check(&providers.require_check());

    decode_layers(layers.to_json()).ok_or(LoadError::NoGuardBlock)
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Config(#[from] ob_config::ConfigError),
    #[error("the root config has no readable guard block")]
    NoGuardBlock,
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|text| text.as_str().map(str::to_owned))
        .collect()
}

fn flag(layers: &Value, block: &str, key: &str) -> Option<bool> {
    layers.get(block)?.as_object()?.get(key)?.as_bool()
}

/// Missing or empty turns the rule off; present and not a list of strings is `None`.
fn optional_strings(guard: &serde_json::Map<String, Value>, key: &str) -> Option<Vec<String>> {
    guard.get(key).map_or_else(|| Some(Vec::new()), strings)
}

fn native_mode(layers: &Value) -> Option<NativeMode> {
    match layers.get("nativeTools")?.get("mode")?.as_str()? {
        "off" => Some(NativeMode::Off),
        "nudge" => Some(NativeMode::Nudge),
        "ban" => Some(NativeMode::Ban),
        _ => None,
    }
}

struct NotBool;

/// Absent or null is `Ok(None)`.
fn optional_flag(
    guard: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<bool>, NotBool> {
    match guard.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_bool().map(Some).ok_or(NotBool),
    }
}

fn gh_window_ms(layers: &Value) -> Option<u64> {
    Some(
        layers
            .get("ghBulk")?
            .get("windowSeconds")?
            .as_u64()?
            .saturating_mul(1000),
    )
}

fn native_allow(layers: &Value) -> Option<Vec<String>> {
    optional_strings(layers.get("nativeTools")?.as_object()?, "allow")
}

/// One entry of the wrong shape makes the whole list `None`.
fn deny_rules(guard: &serde_json::Map<String, Value>) -> Option<Vec<Deny>> {
    guard
        .get("deny")?
        .as_array()?
        .iter()
        .map(|dir| {
            let pattern = dir.get("pattern")?;

            Some(Deny {
                regex: pattern.get("regex")?.as_str()?.to_owned(),
                flags: pattern.get("flags")?.as_str()?.to_owned(),
                reason: dir.get("reason")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

/// Absent is off.
fn lone_poll(guard: &serde_json::Map<String, Value>) -> Option<LonePoll> {
    match guard.get("lonePoll").map(Value::as_str) {
        None => Some(LonePoll::Off),
        Some(Some("record")) => Some(LonePoll::Record),
        Some(Some("refuse")) => Some(LonePoll::Refuse),
        Some(_) => None,
    }
}

/// Anything of the wrong shape is `None`.
fn decode_layers(layers: &Value) -> Option<Config> {
    let guard = layers.get("guard")?.as_object()?;
    let native = native_mode(layers)?;
    let check_wake = flag(layers, "checkWake", "enabled")?;
    let gh_nudge = flag(layers, "ghBulk", "nudge")?;
    let read_paths = strings(guard.get("readPaths")?)?;
    let read_root_config = optional_flag(guard, "readRootConfig").ok()?;
    let deny = deny_rules(guard)?;
    let browser_mcp = optional_flag(guard, "browserMcp")
        .ok()?
        .unwrap_or(false)
        .into();

    Some(Config {
        read_paths,
        local_dirs: optional_strings(guard, "localDirs")?,
        read_root_config,
        deny,
        require_check: optional_strings(guard, "requireCheck")?,
        require_check_scripts: optional_strings(guard, "requireCheckScripts")?,
        check_wake,
        gh_nudge,
        native,
        native_allow: native_allow(layers)?,
        gh_window_ms: gh_window_ms(layers)?,
        browser_mcp,
        lone_poll: lone_poll(guard)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_provider::{CheckedProgram, Facts, Kind, Provider};
    use pretty_assertions::assert_eq;
    use serde_json::json;

    const PROVIDERS: Registry = ob_provider::registry![Provider {
        id: "fake",
        kind: Kind::Language,
        detect: &[],
        requires: &[],
        section: None,
        facts: Facts {
            require_check: &[CheckedProgram {
                at: 0,
                program: "fake-compiler",
            }],
            ..Facts::NONE
        },
    }];

    fn layers(guard: &Value) -> Value {
        json!({ "guard": guard, "checkWake": { "enabled": true }, "ghBulk": { "nudge": false, "windowSeconds": 120 }, "nativeTools": { "mode": "nudge", "allow": ["status"] } })
    }

    fn expected() -> Config {
        Config {
            read_paths: vec!["/shared".into()],
            local_dirs: Vec::new(),
            read_root_config: Some(false),
            deny: vec![Deny {
                regex: "rm -rf".into(),
                flags: String::new(),
                reason: "no".into(),
            }],
            require_check: vec!["nx".into()],
            require_check_scripts: vec!["build".into()],
            check_wake: true,
            gh_nudge: false,
            native: NativeMode::Nudge,
            native_allow: vec!["status".into()],
            gh_window_ms: 120_000,
            browser_mcp: BrowserMcp::Off,
            lone_poll: LonePoll::Off,
        }
    }

    #[test]
    fn a_guard_block_of_the_wrong_shape_is_refused() {
        for guard in [
            json!({}),
            json!({ "readPaths": [1], "deny": [] }),
            json!({ "readPaths": [], "deny": [{ "pattern": "x", "reason": "r" }] }),
            json!({ "readPaths": [], "readRootConfig": "yes", "deny": [] }),
            json!({ "readPaths": [], "deny": [], "requireCheck": "nx" }),
        ] {
            assert_eq!(decode_layers(&layers(&guard)), None, "{guard}");
        }
    }

    #[test]
    fn the_root_config_is_parsed() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "version: 1\nguard:\n  read-paths: [/shared]\n  read-root-config: false\n  deny:\n    - pattern: 'rm -rf'\n      reason: no\n  require-check: [nx]\n  require-check-scripts: [build]\ngh-bulk: {nudge: false}\nnative-tools: {mode: nudge}\n").unwrap();

        assert_eq!(
            load(&config, PROVIDERS).unwrap(),
            Config {
                native_allow: vec![],
                ..expected()
            }
        );
    }

    #[test]
    fn an_unset_require_check_is_every_providers() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");

        for (text, want) in [
            ("version: 1\n", vec!["fake-compiler"]),
            ("guard:\n  require-check: []\n", vec![]),
        ] {
            std::fs::write(&config, text).unwrap();

            assert_eq!(
                load(&config, PROVIDERS).unwrap().require_check,
                want,
                "{text}"
            );
        }
    }

    #[test]
    fn an_invalid_config_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "guard: [broken").unwrap();

        assert!(
            matches!(load(&config, PROVIDERS), Err(LoadError::Config(_))),
            "an unreadable config must not load"
        );
    }
}
