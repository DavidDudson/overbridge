//! The CI gates applied to rows (ports of `src/ci-gate.ts`): a pending row whose pending checks are all gates reads as passing. Which
//! patterns a repo's root config sets is `ob_config::gate_lookup`; the matcher is the caller's, so this holds no regex engine.

use serde_json::{Map, Value};

fn only_gates(row: &Map<String, Value>, gate: Option<&dyn Fn(&str) -> bool>) -> bool {
    let Some(gate) = gate else { return false };
    let pending = row
        .get("pending")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    row.get("ci").and_then(Value::as_str) == Some("pending")
        && row.get("checksCut") != Some(&Value::Bool(true))
        && !pending.is_empty()
        && pending.iter().all(|count| count.as_str().is_some_and(gate))
}

/// A row with its CI gates applied.
///
/// A pending row whose pending checks are all gates reads as passing, with `gated` set.
/// A row gated before is first put back to pending, so a gate that no longer applies lets it go.
#[must_use]
pub fn gate_row(row: &Value, gate: Option<&dyn Fn(&str) -> bool>) -> Value {
    let Some(fields) = row.as_object() else {
        return row.clone();
    };
    let was_gated = fields
        .get("gated")
        .is_some_and(|group| !matches!(group, Value::Null | Value::Bool(false)));
    let mut raw = fields.clone();
    if was_gated {
        raw.shift_remove("gated");
        raw.insert("ci".into(), "pending".into());
    }
    if only_gates(&raw, gate) {
        raw.insert("ci".into(), "success".into());
        raw.insert("gated".into(), true.into());
    }
    Value::Object(raw)
}

/// `rows` with each repo's gates applied; `gate_of` gives the matcher of a repo slug (`owner/name`).
#[must_use]
pub fn gate_rows<Message>(
    rows: &[Value],
    gate_of: impl Fn(&str) -> Option<Message>,
    is_gate: impl Fn(&Message, &str) -> bool,
) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let slug = row.get("repo").and_then(Value::as_str).unwrap_or("");
            let gate = gate_of(slug);
            let test = |name: &str| gate.as_ref().is_some_and(|group| is_gate(group, name));
            let check: &dyn Fn(&str) -> bool = &test;
            gate_row(row, gate.as_ref().map(|_| check))
        })
        .collect()
}
