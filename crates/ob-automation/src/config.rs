//! The `automation:` section of the root `config.yml`.

use ob_section::{Reload, Scope, Section};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
