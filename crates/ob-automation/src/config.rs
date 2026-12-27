//! The `automation:` section of the root `config.yml`.

use std::path::Path;

use ob_section::{Reload, Scope, Section};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const THIRTY_DAYS_MS: u64 = 2_592_000_000;
const SIXTEEN_MIB: u64 = 16_777_216;

/// How long and how much of the automation log is kept. Only the root `config.yml` sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct AutomationSection {
    /// Entries older than this are dropped.
    pub max_age: Duration,
    /// The most the log holds on disk. A quarter is for no-op scans, the rest for actions.
    pub max_size: ByteSize,
}

impl AutomationSection {
    /// The limits the root `config.yml` sets, read with the caller's YAML parser. No file means the defaults. A file that
    /// cannot be read or parsed drops nothing, so a typo cannot prune history the user asked to keep.
    #[must_use]
    pub fn of_root(root: &Path, parse: impl FnOnce(&str) -> Option<Value>) -> Self {
        match std::fs::read_to_string(root.join("config.yml")) {
            Ok(text) => parse(&text)
                .and_then(|top| Self::load(&top).ok())
                .unwrap_or_else(Self::keep_all),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self::keep_all(),
        }
    }

    /// Limits that drop nothing, for when the configured ones cannot be read.
    #[must_use]
    pub fn keep_all() -> Self {
        Self {
            max_age: Duration::from(Millis::from(u64::MAX)),
            max_size: ByteSize::from(Bytes::from(u64::MAX)),
        }
    }
}

impl Default for AutomationSection {
    fn default() -> Self {
        Self {
            max_age: Duration::from(Millis::from(THIRTY_DAYS_MS)),
            max_size: ByteSize::from(Bytes::from(SIXTEEN_MIB)),
        }
    }
}

impl Section for AutomationSection {
    const NAME: &'static str = "automation";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}
