//! The `private:` config section.

use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The `private:` section: what else must stay out of public repos. Root-only, since `allow` loosens the check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct PrivateSection {
    /// More words or phrases to refuse, matched whole and ignoring case.
    pub terms: Vec<String>,
    /// More regular expressions to refuse, ignoring case.
    pub patterns: Vec<String>,
    /// Derived or listed terms that are fine to publish, such as an owner name that is also an ordinary word, and the
    /// ids of findings a person has let through.
    pub allow: Vec<String>,
}

impl Section for PrivateSection {
    const NAME: &'static str = "private";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
}
