use serde_json::{Map, Value, json};

use crate::js::{Obj, def};
use crate::problems::Problems;

const CRITERIA: &[&str] = &["labels", "priority", "parent", "fields"];

const SHAPE: &str = "expected a list of { add, labels, priority, parent, fields }";

fn parse_fields(pred: &mut Problems, entry: &Obj, at: &str) -> Map<String, Value> {
    let here = format!("{at}.fields");
    let Some(raw) = def(entry, "fields") else {
        return Map::new();
    };
    let Value::Object(fields) = raw else {
        pred.add(
            &here,
            "expected a mapping of field name to a list of values",
        );

        return Map::new();
    };

    fields
        .keys()
        .filter_map(|name| {
            let values = pred.string_list(fields, name, &here)?;

            if values.is_empty() {
                pred.add(&format!("{here}.{name}"), "name at least one value");
            }

            Some((name.clone(), json!(values)))
        })
        .collect()
}

/// `pr-label-rules`: every entry names the labels to `add` to a PR whose work item matches all its criteria.
pub(super) fn parse_pr_label_rules(pred: &mut Problems, raw: Option<&Value>) -> Vec<Value> {
    let Some(raw) = raw.filter(|found| !found.is_null()) else {
        return Vec::new();
    };
    let Value::Array(raw) = raw else {
        pred.add("pr-label-rules", SHAPE);

        return Vec::new();
    };

    raw.iter()
        .enumerate()
        .filter_map(|(idx, entry)| parse_rule(pred, entry, &format!("pr-label-rules[{idx}]")))
        .collect()
}

fn parse_rule(pred: &mut Problems, entry: &Value, at: &str) -> Option<Value> {
    let Value::Object(entry) = entry else {
        pred.add(
            at,
            "expected a mapping with add and at least one of labels, priority, parent, fields",
        );

        return None;
    };
    let allowed: Vec<&str> = std::iter::once("add")
        .chain(CRITERIA.iter().copied())
        .collect();
    pred.unknown_keys(entry, &allowed, at);
    let add = pred.string_list(entry, "add", at).unwrap_or_default();
    let labels = pred.string_list(entry, "labels", at).unwrap_or_default();
    let priority = pred.string_list(entry, "priority", at).unwrap_or_default();
    let parent = pred.string_list(entry, "parent", at).unwrap_or_default();
    let fields = parse_fields(pred, entry, at);

    super::agent::check_parents(pred, &parent, at);

    if add.is_empty() {
        pred.add(&format!("{at}.add"), "name at least one label to add");
    }

    if labels.is_empty() && priority.is_empty() && parent.is_empty() && fields.is_empty() {
        pred.add(at, &format!("set at least one of {}", CRITERIA.join(", ")));

        return None;
    }

    Some(
        json!({ "add": add, "labels": labels, "priority": priority, "parent": parent, "fields": fields }),
    )
}
