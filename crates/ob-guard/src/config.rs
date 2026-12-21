//! The guard's view of the root config.
//!
//! It is the `guard-config.json` cache the removed TypeScript guard kept (`src/guard-config.ts`),
//! read under its key when one still matches, and `ob-config` when it does not (nothing writes the cache now).

use std::os::unix::fs::MetadataExt as _;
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

/// Where the cache and the root config sit, and the build the cache must have been written by.
#[derive(Debug, Clone, Copy)]
pub struct Sources<'a> {
    pub cache: &'a Path,
    pub config: &'a Path,
    /// The TypeScript build's version (`overbridgeVersion()`); `dev` and an empty value never use the cache.
    pub version: &'a str,
    /// `OVERBRIDGE_NO_GUARD_CACHE` is set.
    pub no_cache: bool,
}

/// Slack when comparing the cached millisecond timestamps, which JavaScript computed from the same timespec as double arithmetic.
const MS_SLACK: f64 = 0.002;

/// The guard config: the cache when its key matches, else the root config parsed by `ob-config`.
///
/// # Errors
/// The root config is invalid or unreadable. The caller blocks: the guard fails closed.
pub fn load(src: &Sources<'_>) -> Result<Config, LoadError> {
    if let Some(hit) = read_cache(src) {
        return Ok(hit);
    }

    let layers = ob_config::load_root_layers(src.config)?;

    decode_layers(Some(layers.to_json())).ok_or(LoadError::NoGuardBlock)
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

/// The cached config when the file's key is the one for `src.config` right now.
#[must_use]
pub fn read_cache(src: &Sources<'_>) -> Option<Config> {
    if src.no_cache || src.version.is_empty() || src.version == "dev" {
        return None;
    }

    let raw: Value = serde_json::from_str(&std::fs::read_to_string(src.cache).ok()?).ok()?;

    if !key_matches(raw.get("key")?.as_str()?, src.config, src.version) {
        return None;
    }

    decode_layers(raw.get("layers"))
}

/// Whether `key` is `<version>|absent` for a missing file, or `<version>|<mtimeMs>|<ctimeMs>|<size>` for `config`.
fn key_matches(key: &str, config: &Path, version: &str) -> bool {
    let Some(rest) = key
        .strip_prefix(version)
        .and_then(|rule| rule.strip_prefix('|'))
    else {
        return false;
    };

    let Ok(meta) = std::fs::metadata(config) else {
        return rest == "absent";
    };

    let mut parts = rest.split('|');
    let (Some(found), Some(ch), Some(text), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let (Ok(found), Ok(ch), Ok(text)) =
        (found.parse::<f64>(), ch.parse::<f64>(), text.parse::<u64>())
    else {
        return false;
    };

    text == meta.size()
        && close(found, meta.mtime(), meta.mtime_nsec())
        && close(ch, meta.ctime(), meta.ctime_nsec())
}

/// A timestamp part as a double, as JavaScript reads it: two exact 32-bit halves, rounded once.
fn float(value: i64) -> f64 {
    let high = i32::try_from(value >> 32).unwrap_or(i32::MAX);
    let low = u32::try_from(value & i64::from(u32::MAX)).unwrap_or(u32::MAX);
    f64::from(high).mul_add(4_294_967_296.0, f64::from(low))
}

fn close(cached_ms: f64, secs: i64, nanos: i64) -> bool {
    (cached_ms - float(secs).mul_add(1000.0, float(nanos) / 1e6)).abs() <= MS_SLACK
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

/// The layers the guard reads, field by field; anything that does not have the shape `pickGuardLayers` wrote is `None`.
#[must_use]
pub fn decode_layers(layers: Option<&Value>) -> Option<Config> {
    let layers = layers?;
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

    fn cache_text(key: &str) -> String {
        json!({
            "key": key,
            "layers": layers(&json!({ "readPaths": ["/shared"], "readRootConfig": false, "deny": [{ "pattern": { "regex": "rm -rf", "flags": "" }, "reason": "no" }], "requireCheck": ["nx"], "requireCheckScripts": ["build"] }))
        })
        .to_string()
    }

    fn key_of(config: &Path, version: &str) -> String {
        let found = std::fs::metadata(config).unwrap();

        let ms = |text: i64, name: i64| float(text).mul_add(1000.0, float(name) / 1e6);

        format!(
            "{version}|{}|{}|{}",
            ms(found.mtime(), found.mtime_nsec()),
            ms(found.ctime(), found.ctime_nsec()),
            found.size()
        )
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
    fn a_cache_with_the_current_key_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        let cache = dir.path().join("guard-config.json");
        std::fs::write(&config, "version: 1\n").unwrap();
        std::fs::write(&cache, cache_text(&key_of(&config, "v1.2.3"))).unwrap();
        let src = |version, no_cache| Sources {
            cache: &cache,
            config: &config,
            version,
            no_cache,
        };

        assert_eq!(read_cache(&src("v1.2.3", false)), Some(expected()));
        assert_eq!(read_cache(&src("v1.2.4", false)), None, "another version");
        assert_eq!(read_cache(&src("v1.2.3", true)), None, "cache switched off");
    }

    #[test]
    fn a_dev_build_and_an_edited_config_miss() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        let cache = dir.path().join("guard-config.json");
        std::fs::write(&config, "version: 1\n").unwrap();
        std::fs::write(&cache, cache_text(&key_of(&config, "dev"))).unwrap();
        let src = |version| Sources {
            cache: &cache,
            config: &config,
            version,
            no_cache: false,
        };

        assert_eq!(read_cache(&src("dev")), None, "dev never caches");

        std::fs::write(&cache, cache_text(&key_of(&config, "v1"))).unwrap();
        std::fs::write(&config, "version: 1\nguard: {}\n").unwrap();

        assert_eq!(read_cache(&src("v1")), None, "size changed");
    }

    #[test]
    fn an_absent_config_matches_only_the_absent_key() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        let cache = dir.path().join("guard-config.json");
        let src = Sources {
            cache: &cache,
            config: &config,
            version: "v1",
            no_cache: false,
        };

        std::fs::write(&cache, cache_text("v1|absent")).unwrap();
        assert_eq!(read_cache(&src), Some(expected()));

        std::fs::write(&cache, cache_text("v1|1|2|3")).unwrap();
        assert_eq!(read_cache(&src), None);
    }

    #[test]
    fn a_cache_of_the_wrong_shape_is_a_miss() {
        for guard in [
            json!({}),
            json!({ "readPaths": [1], "deny": [] }),
            json!({ "readPaths": [], "deny": [{ "pattern": "x", "reason": "r" }] }),
            json!({ "readPaths": [], "readRootConfig": "yes", "deny": [] }),
            json!({ "readPaths": [], "deny": [], "requireCheck": "nx" }),
        ] {
            assert_eq!(decode_layers(Some(&layers(&guard))), None, "{guard}");
        }
    }

    #[test]
    fn a_miss_parses_the_root_config() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yml");
        std::fs::write(&config, "version: 1\nguard:\n  read-paths: [/shared]\n  read-root-config: false\n  deny:\n    - pattern: 'rm -rf'\n      reason: no\n  require-check: [nx]\n  require-check-scripts: [build]\ngh-bulk: {nudge: false}\nnative-tools: {mode: nudge}\n").unwrap();
        let src = Sources {
            cache: &dir.path().join("none.json"),
            config: &config,
            version: "dev",
            no_cache: false,
        };

        assert_eq!(
            load(&src).unwrap(),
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
        let src = Sources {
            cache: &dir.path().join("none.json"),
            config: &config,
            version: "dev",
            no_cache: false,
        };

        assert!(
            matches!(load(&src), Err(LoadError::Config(_))),
            "an unreadable config must not load"
        );
    }
}
