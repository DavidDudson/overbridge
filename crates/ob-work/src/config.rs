//! The `work:` config section: what the work-item commands tell an agent.

use ob_section::{Reload, Scope, Section};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// When a phase change asks for a handoff.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Handoff {
    /// A phase change with more than this percentage of the context window used tells the agent to write a
    /// handoff. Unset is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 100))]
    pub context_pct: Option<u8>,
}

/// The `work:` section.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct WorkSection {
    /// Handoffs asked for at a phase boundary.
    pub handoff: Handoff,
}

impl Section for WorkSection {
    const NAME: &'static str = "work";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::*;

    #[rstest]
    #[case::absent(json!({}), Ok(None))]
    #[case::set(json!({"work": {"handoff": {"context-pct": 70}}}), Ok(Some(70)))]
    #[case::text(json!({"work": {"handoff": {"context-pct": "70%"}}}), Err(()))]
    #[case::unknown_key(json!({"work": {"handoff": {"pct": 70}}}), Err(()))]
    fn the_threshold_is_unset_or_a_number(
        #[case] root: Value,
        #[case] read: Result<Option<u8>, ()>,
    ) {
        let got = WorkSection::load(&root)
            .map(|section| section.handoff.context_pct)
            .map_err(drop);

        assert_eq!(got, read);
    }
}
