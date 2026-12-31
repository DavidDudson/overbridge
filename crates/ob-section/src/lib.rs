//! The config section contract. See `docs/config-sections.md`.
//!
//! A crate with tunables implements [`Section`] for one struct and reads it with [`Section::load`]; `ob-config`
//! combines the [`SectionInfo`]s without knowing them.

use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reload {
    /// Read again on use, or on SIGHUP or a changed file in the daemon.
    Hot,
    /// A change needs a restart.
    Restart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only the root `config.yml`: the section can loosen safety, so a repo file never sets it.
    Root,
    /// Root `config.yml` (top level, `owners`, `repos`) and a repo's `overbridge.yml`.
    Repo,
    /// Only the root `config.yml`, per repo too (top level, `owners`, `repos`): a repo file never sets it.
    RootPerRepo,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{section}: {message}")]
pub struct SectionError {
    section: &'static str,
    message: String,
}

impl SectionError {
    #[must_use]
    pub fn new(section: &'static str, message: impl Into<String>) -> Self {
        Self {
            section,
            message: message.into(),
        }
    }
}

/// `Default` holds every default, as literals.
///
/// Derive `Serialize`, `Deserialize`, `JsonSchema` with `#[serde(rename_all = "kebab-case", deny_unknown_fields,
/// default)]`.
pub trait Section: Default + Serialize + DeserializeOwned + JsonSchema {
    /// The top-level config key: the crate name without `ob-` (`obd` stays `obd`).
    const NAME: &'static str;
    const RELOAD: Reload;
    const SCOPE: Scope;
    /// Whether `OVERBRIDGE_<SECTION>_<KEY>` may override its scalar keys.
    const ENV: bool = false;

    /// This section from the effective config (the merged mapping holding `<NAME>:`); the default when absent or null.
    ///
    /// # Errors
    /// An unknown key, a wrong type or a bad unit.
    fn load(effective: &Value) -> Result<Self, SectionError> {
        match effective.get(Self::NAME) {
            None | Some(Value::Null) => Ok(Self::default()),
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|error| SectionError::new(Self::NAME, error.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SectionInfo {
    name: &'static str,
    reload: Reload,
    scope: Scope,
    env: bool,
    schema: fn() -> Value,
    defaults: fn() -> Value,
    /// `defaults` came from `with_defaults`, so the schema takes its defaults from it too.
    overridden: bool,
}

fn schema_of<S: Section>() -> Value {
    let mut settings = SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<S>();
    let mut value = serde_json::to_value(&schema).unwrap_or(Value::Null);

    if let Value::Object(map) = &mut value {
        map.remove("$schema");
    }

    value
}

fn defaults_of<S: Section>() -> Value {
    serde_json::to_value(S::default()).unwrap_or(Value::Null)
}

/// The schema's per-key defaults, taken from `defaults`.
fn set_defaults(schema: &mut Value, defaults: &Value) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };

    for (key, property) in properties {
        if let (Some(old), Some(new)) = (property.get_mut("default"), defaults.get(key)) {
            old.clone_from(new);
        }
    }
}

impl SectionInfo {
    #[must_use]
    pub const fn of<S: Section>() -> Self {
        Self {
            name: S::NAME,
            reload: S::RELOAD,
            scope: S::SCOPE,
            env: S::ENV,
            schema: schema_of::<S>,
            defaults: defaults_of::<S>,
            overridden: false,
        }
    }

    /// The entry with defaults the section type cannot build on its own.
    #[must_use]
    pub const fn with_defaults(self, defaults: fn() -> Value) -> Self {
        Self {
            defaults,
            overridden: true,
            ..self
        }
    }

    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    #[must_use]
    pub const fn reload(&self) -> Reload {
        self.reload
    }

    #[must_use]
    pub const fn scope(&self) -> Scope {
        self.scope
    }

    #[must_use]
    pub const fn env(&self) -> bool {
        self.env
    }

    /// Draft 2020-12, subschemas inlined, no `$schema`.
    #[must_use]
    pub fn schema(&self) -> Value {
        let mut schema = (self.schema)();
        if self.overridden {
            set_defaults(&mut schema, &self.defaults());
        }

        schema
    }

    /// Every key at its compiled default, as JSON with kebab-case keys.
    #[must_use]
    pub fn defaults(&self) -> Value {
        (self.defaults)()
    }
}

#[cfg(test)]
mod tests {
    use ob_units::{ByteSize, Duration};
    use schemars::JsonSchema;
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    use super::*;

    /// A section used only by these tests.
    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
    #[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
    struct Sample {
        /// How long to wait.
        wait: Duration,
        /// How much to keep.
        keep: ByteSize,
        /// Names to skip.
        skip: Vec<String>,
    }

    impl Default for Sample {
        fn default() -> Self {
            Self {
                wait: "30s".parse().unwrap(),
                keep: "64MiB".parse().unwrap(),
                skip: vec!["a".into()],
            }
        }
    }

    impl Section for Sample {
        const NAME: &'static str = "sample";
        const RELOAD: Reload = Reload::Hot;
        const SCOPE: Scope = Scope::Repo;
    }

    #[test]
    fn absent_or_null_is_the_default() {
        assert_eq!(Sample::load(&json!({})).unwrap(), Sample::default());
        assert_eq!(
            Sample::load(&json!({ "sample": null })).unwrap(),
            Sample::default()
        );
    }

    #[test]
    fn a_partial_section_fills_the_rest_from_the_default() {
        let got = Sample::load(&json!({ "sample": { "wait": "2m" } })).unwrap();
        assert_eq!(got.wait.to_string(), "2m");
        assert_eq!(got.keep.to_string(), "64MiB");
    }

    #[test]
    fn an_unknown_key_or_a_bare_number_is_an_error() {
        let unknown = Sample::load(&json!({ "sample": { "waits": "2m" } })).unwrap_err();
        assert!(
            unknown.to_string().contains("unknown field `waits`"),
            "{unknown}"
        );
        let bare = Sample::load(&json!({ "sample": { "wait": 30 } })).unwrap_err();
        assert!(bare.to_string().starts_with("sample: "), "{bare}");
    }

    #[test]
    fn info_carries_the_defaults_and_a_schema_with_descriptions() {
        let info = SectionInfo::of::<Sample>();
        assert_eq!(info.name(), "sample");
        assert_eq!(
            info.defaults(),
            json!({ "wait": "30s", "keep": "64MiB", "skip": ["a"] })
        );
        let schema = info.schema();
        assert_eq!(schema["properties"]["wait"]["type"], "string");
        assert_eq!(
            schema["properties"]["wait"]["pattern"],
            "^(?:[0-9]+(?:ms|s|m|h|d))+$"
        );
        assert_eq!(schema["properties"]["skip"]["type"], "array");
        assert_eq!(schema["additionalProperties"], false);
    }
}
