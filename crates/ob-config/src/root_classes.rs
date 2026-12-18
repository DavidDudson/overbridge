//! `priority-classes`: the root's list of check priority classes, highest first.

use crate::js::{Obj, def, fmt_num, num_json, stringify, whole};
use crate::problems::Problems;
use serde_json::Value;

const MIN_WORKSPACE_NICE: f64 = 1.0;
const MAX_NICE: f64 = 19.0;

pub(crate) fn parse_classes(pred: &mut Problems, raw: &Obj) -> Option<Vec<Value>> {
    let list = def(raw, "priority-classes")?;
    let Some(list) = list.as_array().filter(|items| !items.is_empty()) else {
        pred.add(
            "priority-classes",
            "expected a non-empty list of { name, icon, default? }, highest first",
        );

        return None;
    };
    let mut classes: Vec<Obj> = Vec::new();

    for (idx, entry) in list.iter().enumerate() {
        let at = format!("priority-classes[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&at, "expected a mapping with name and icon");

            continue;
        };

        classes.extend(parse_class_entry(pred, entry, &at));
    }

    check_class_names(pred, &classes);

    Some(classes.into_iter().map(Value::Object).collect())
}

/// One priority class at `at`; `None` when it has no name or icon.
fn parse_class_entry(pred: &mut Problems, entry: &Obj, at: &str) -> Option<Obj> {
    pred.unknown_keys(
        entry,
        &["name", "icon", "default", "nice", "background"],
        at,
    );
    let name = pred.string(entry, "name", at, true);
    let icon = pred.string(entry, "icon", at, true);

    for key in ["default", "background"] {
        if let Some(val) = entry.get(key)
            && !val.is_boolean()
        {
            pred.add(&format!("{at}.{key}"), "expected true or false");
        }
    }

    let nice_ok = parse_class_nice(pred, entry, at);
    let (Some(name), Some(icon)) = (name, icon) else {
        return None;
    };
    let mut cls = Obj::new();
    cls.insert("name".into(), name.into());
    cls.insert("icon".into(), icon.into());

    if entry.get("default") == Some(&Value::Bool(true)) {
        cls.insert("default".into(), true.into());
    }

    if let Some(number) = nice_ok {
        cls.insert("nice".into(), num_json(number));
    }

    if entry.get("background") == Some(&Value::Bool(true)) {
        cls.insert("background".into(), true.into());
    }

    Some(cls)
}

/// The `nice` value when it is a whole number in range; otherwise a problem is recorded.
fn parse_class_nice(pred: &mut Problems, entry: &Obj, at: &str) -> Option<f64> {
    let nice = entry.get("nice");
    let nice_ok = nice
        .and_then(whole)
        .filter(|number| (MIN_WORKSPACE_NICE..=MAX_NICE).contains(number));

    if let Some(nice) = nice
        && nice_ok.is_none()
    {
        pred.add(&format!("{at}.nice"), &format!("expected a whole number from {} to {} (0 belongs to the multiplexer and the sidebars), got {}", fmt_num(MIN_WORKSPACE_NICE), fmt_num(MAX_NICE), stringify(nice)));
    }

    nice_ok
}

/// Class names are unique and at most one class is the default.
fn check_class_names(pred: &mut Problems, classes: &[Obj]) {
    let names: Vec<&str> = classes
        .iter()
        .map(|ch| ch["name"].as_str().unwrap_or_default())
        .collect();

    for (idx, number) in names.iter().enumerate() {
        if names.iter().position(|item| item == number) != Some(idx) {
            pred.add("priority-classes", &format!("\"{number}\" is listed twice"));
        }
    }

    if classes
        .iter()
        .filter(|ch| ch.contains_key("default"))
        .count()
        > 1
    {
        pred.add("priority-classes", "only one class can be the default");
    }
}
