//! The `browser` settings of a repo.

use serde_json::Value;

/// Minutes a hidden browser may idle before it is closed.
pub const DEFAULT_IDLE_CLOSE_MINUTES: u32 = 10;

const KNOWN_KEYS: [&str; 3] = ["mode", "idle-close-minutes", "profile"];

/// When the browser opens by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserMode {
    /// Open when an app is ready.
    Auto,
    /// Open only when asked: an app an agent started must not steal the diff.
    #[default]
    Manual,
    /// Never open.
    Off,
}

/// Whose cookies a browser profile holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProfileScope {
    /// One profile per workspace: cookies ignore ports, so two workspaces of one repo would share a session.
    #[default]
    Workspace,
    /// One profile per repo.
    Repo,
}

/// A `browser` value that cannot be used.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    /// A key holds the wrong kind of value or an unknown name.
    #[error("browser.{key}: {why}")]
    Invalid { key: &'static str, why: String },
}

/// The settings with their defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserConfig {
    pub mode: BrowserMode,
    /// Minutes hidden before the browser closes; 0 keeps it until something else closes it.
    pub idle_close_minutes: u32,
    pub profile: ProfileScope,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            mode: BrowserMode::default(),
            idle_close_minutes: DEFAULT_IDLE_CLOSE_MINUTES,
            profile: ProfileScope::default(),
        }
    }
}

fn invalid(key: &'static str, why: &str) -> ConfigError {
    ConfigError::Invalid {
        key,
        why: why.to_owned(),
    }
}

impl BrowserConfig {
    /// Reads a `browser` object; a missing key keeps its default and `None` is all defaults.
    ///
    /// # Errors
    ///
    /// A value that is not an object, or a key with an unknown name or the wrong kind of value.
    pub fn from_json(value: Option<&Value>) -> Result<Self, ConfigError> {
        let mut config = Self::default();
        let Some(value) = value else {
            return Ok(config);
        };
        let Some(map) = value.as_object() else {
            return Err(invalid("browser", "must be an object"));
        };
        if let Some(key) = map.keys().find(|key| !KNOWN_KEYS.contains(&key.as_str())) {
            return Err(ConfigError::Invalid {
                key: "browser",
                why: format!("unknown key {key}"),
            });
        }
        if let Some(mode) = map.get("mode") {
            config.mode = match mode.as_str() {
                Some("auto") => BrowserMode::Auto,
                Some("manual") => BrowserMode::Manual,
                Some("off") => BrowserMode::Off,
                _ => return Err(invalid("mode", "must be auto, manual or off")),
            };
        }
        if let Some(minutes) = map.get("idle-close-minutes") {
            config.idle_close_minutes = minutes
                .as_u64()
                .map(|count| u32::try_from(count).unwrap_or(u32::MAX))
                .ok_or_else(|| {
                    invalid("idle-close-minutes", "must be a whole number of minutes")
                })?;
        }
        if let Some(profile) = map.get("profile") {
            config.profile = match profile.as_str() {
                Some("workspace") => ProfileScope::Workspace,
                Some("repo") => ProfileScope::Repo,
                _ => return Err(invalid("profile", "must be workspace or repo")),
            };
        }
        Ok(config)
    }

    /// Reads the `browser` block of a resolved repo config (`ob-config` spells its keys in camelCase).
    ///
    /// # Errors
    ///
    /// The same as [`Self::from_json`].
    pub fn from_resolved(config: &Value) -> Result<Self, ConfigError> {
        let Some(mut map) = config.get("browser").and_then(Value::as_object).cloned() else {
            return Self::from_json(config.get("browser"));
        };

        if let Some(minutes) = map.remove("idleCloseMinutes") {
            map.insert("idle-close-minutes".to_owned(), minutes);
        }

        Self::from_json(Some(&Value::Object(map)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_keys_keep_defaults() {
        let config = BrowserConfig::from_json(None).unwrap();
        assert_eq!(
            config,
            BrowserConfig {
                mode: BrowserMode::Manual,
                idle_close_minutes: 10,
                profile: ProfileScope::Workspace
            }
        );
        assert_eq!(BrowserConfig::from_json(Some(&json!({}))).unwrap(), config);
    }

    #[test]
    fn a_resolved_config_is_read_in_its_camel_case_spelling() {
        let resolved =
            json!({"browser": {"mode": "off", "idleCloseMinutes": 3, "profile": "repo"}});

        assert_eq!(
            BrowserConfig::from_resolved(&resolved).unwrap(),
            BrowserConfig {
                mode: BrowserMode::Off,
                idle_close_minutes: 3,
                profile: ProfileScope::Repo
            }
        );
        assert_eq!(
            BrowserConfig::from_resolved(&json!({})).unwrap(),
            BrowserConfig::default()
        );
    }

    #[test]
    fn every_key_is_read() {
        let value = json!({"mode": "auto", "idle-close-minutes": 0, "profile": "repo"});
        let config = BrowserConfig::from_json(Some(&value)).unwrap();
        assert_eq!(
            config,
            BrowserConfig {
                mode: BrowserMode::Auto,
                idle_close_minutes: 0,
                profile: ProfileScope::Repo
            }
        );
    }

    #[test]
    fn bad_values_name_their_key() {
        let cases = [
            (json!("auto"), "browser"),
            (json!({"idle_close_minutes": 5}), "browser"),
            (json!({"mode": "always"}), "mode"),
            (json!({"idle-close-minutes": -1}), "idle-close-minutes"),
            (json!({"idle-close-minutes": "10"}), "idle-close-minutes"),
            (json!({"profile": "user"}), "profile"),
        ];
        for (value, key) in cases {
            match BrowserConfig::from_json(Some(&value)) {
                Err(ConfigError::Invalid { key: got, .. }) => assert_eq!(got, key, "{value}"),
                other => panic!("{value}: {other:?}"),
            }
        }
    }
}
