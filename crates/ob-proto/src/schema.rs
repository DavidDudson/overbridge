//! JSON Schema export. `proto/schemas` is generated from this list.

use schemars::{JsonSchema, schema_for};
use serde_json::Value;

use crate::hook::{HookDecision, HookInput, HookOutput};

fn schema_of<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or(Value::Null)
}

/// Every exported schema as (file stem, schema), in a stable order.
pub fn all() -> Vec<(&'static str, Value)> {
    vec![
        ("hook-input", schema_of::<HookInput>()),
        ("hook-output", schema_of::<HookOutput>()),
        ("hook-decision", schema_of::<HookDecision>()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn exports_every_schema_once_and_non_null() {
        let all = all();
        let names: Vec<_> = all.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["hook-input", "hook-output", "hook-decision"]);
        assert!(
            all.iter().all(|(_, s)| s.get("$schema").is_some()),
            "each schema names its draft"
        );
    }

    #[test]
    fn input_schema_lists_the_events() {
        let (_, schema) = &all()[0];
        let text = schema.to_string();
        assert!(
            text.contains("SubagentStop"),
            "event enum is in the schema: {text}"
        );
    }
}
