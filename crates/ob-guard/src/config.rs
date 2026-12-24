//! The guard's view of the root config.
//!
//! Parsed from the root `config.yml` by `ob-config`.

use std::path::Path;

use serde_json::Value;

use crate::tools::{BrowserMcp, NativeMode};

/// One `guard.deny` rule: a JavaScript regular expression over the command text, and why it blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deny {
    pub regex: String,
    pub flags: String,
    pub reason: String,
}

/// What the guard reads of the `guard` block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    pub read_paths: Vec<String>,
    /// `None` when the config does not say; only `false` turns the exception off.
    pub read_root_config: Option<bool>,
    pub deny: Vec<Deny>,
    /// Programs a Bash call may run only inside `overbridge check`.
    pub require_check: Vec<String>,
    /// Package script names that go through `overbridge check` too.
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
    /// `watch.local-review`.
    pub local_review: bool,
    /// `guard.browser-mcp`.
    pub browser_mcp: BrowserMcp,
}

/// The guard config: the root config at `config`, parsed by `ob-config`.
///
/// # Errors
/// The root config is invalid or unreadable. The caller blocks: the guard fails closed.
pub fn load(config: &Path) -> Result<Config, LoadError> {
    let layers = ob_config::load_root_layers(config)?;

    decode_layers(layers.to_json()).ok_or(LoadError::NoGuardBlock)
}

/// Why the guard config could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The root config is unreadable or invalid.
    #[error(transparent)]
    Config(#[from] ob_config::ConfigError),
    /// The root config parsed but holds no guard block the guard can read.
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

/// A list the config may leave out (an empty list turns the rule off); present and not a list of strings is `None`.
fn optional_strings(guard: &serde_json::Map<String, Value>, key: &str) -> Option<Vec<String>> {
    guard.get(key).map_or_else(|| Some(Vec::new()), strings)
}

/// The native-tools mode; an unknown mode is `None`.
fn native_mode(layers: &Value) -> Option<NativeMode> {
    match layers.get("nativeTools")?.get("mode")?.as_str()? {
        "off" => Some(NativeMode::Off),
        "nudge" => Some(NativeMode::Nudge),
        "ban" => Some(NativeMode::Ban),
        _ => None,
    }
}

/// A flag value that is not a bool.
struct NotBool;

/// The optional `readRootConfig` flag: absent or null is `Ok(None)`, a non-bool is an error.
fn optional_flag(
    guard: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<bool>, NotBool> {
    match guard.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value.as_bool().map(Some).ok_or(NotBool),
    }
}

/// The window of the `gh` bulk nudge, in milliseconds.
fn gh_window_ms(layers: &Value) -> Option<u64> {
    Some(
        layers
            .get("ghBulk")?
            .get("windowSeconds")?
            .as_u64()?
            .saturating_mul(1000),
    )
}

/// The native tools the config allows.
fn native_allow(layers: &Value) -> Option<Vec<String>> {
    optional_strings(layers.get("nativeTools")?.as_object()?, "allow")
}

/// The deny rules; any entry of the wrong shape makes the whole list `None`.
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

/// The layers the guard reads, field by field; anything of the wrong shape is `None`.
fn decode_layers(layers: &Value) -> Option<Config> {
    let guard = layers.get("guard")?.as_object()?;
    let native = native_mode(layers)?;
    let check_wake = flag(layers, "checkWake", "enabled")?;
    let gh_nudge = flag(layers, "ghBulk", "nudge")?;
    let local_review = flag(layers, "watch", "localReview")?;
    let read_paths = strings(guard.get("readPaths")?)?;
    let read_root_config = optional_flag(guard, "readRootConfig").ok()?;
    let deny = deny_rules(guard)?;
    let browser_mcp = optional_flag(guard, "browserMcp")
        .ok()?
        .unwrap_or(false)
        .into();

    Some(Config {
        read_paths,
        read_root_config,
        deny,
        require_check: optional_strings(guard, "requireCheck")?,
        require_check_scripts: optional_strings(guard, "requireCheckScripts")?,
        check_wake,
        gh_nudge,
        native,
        native_allow: native_allow(layers)?,
        gh_window_ms: gh_window_ms(layers)?,
        local_review,
        browser_mcp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn layers(guard: &Value) -> Value {
        json!({ "guard": guard, "checkWake": { "enabled": true }, "ghBulk": { "nudge": false, "windowSeconds": 120 }, "nativeTools": { "mode": "nudge", "allow": ["status"] }, "watch": { "localReview": true } })
    }

    fn expected() -> Config {
        Config {
            read_paths: vec!["/shared".into()],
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
            local_review: true,
            browser_mcp: BrowserMcp::Off,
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
            load(&config).unwrap(),
            Config {
                native_allow: vec![],
                ..expected()
            }
        );
    }

    #[test]
    fn an_invalid_config_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "guard: [broken").unwrap();

        assert!(
            matches!(load(&config), Err(LoadError::Config(_))),
            "an unreadable config must not load"
        );
    }
}
