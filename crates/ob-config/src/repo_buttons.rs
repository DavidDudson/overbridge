//! One entry of `buttons`: its id, label, action and side.

use crate::js::Obj;
use crate::problems::Problems;
use serde_json::Value;
use std::collections::HashSet;

const BUTTON_KEYS: &[&str] = &["id", "label", "status", "run", "url", "side"];

/// Report an app or button id that does not start with a letter or digit or uses other characters than `.`, `_` and `-`.
pub(crate) fn check_app_id(pred: &mut Problems, id: Option<&String>, at: &str) {
    let Some(id) = id else {
        return;
    };
    let mut chars = id.chars();
    let valid = chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));

    if !valid {
        pred.add(
            &format!("{at}.id"),
            &format!(
                "'{id}' must start with a letter or digit and use only letters, digits, '.', '_' and '-'"
            ),
        );
    }
}

pub(crate) fn validate_button(
    pred: &mut Problems,
    entry: &Obj,
    here: &str,
    seen: &mut HashSet<String>,
) -> Option<Value> {
    pred.unknown_keys(entry, BUTTON_KEYS, here);
    let id = pred.string(entry, "id", here, true);

    check_app_id(pred, id.as_ref(), here);

    record_button_id(pred, id.as_ref(), here, seen);

    let label = pred.string(entry, "label", here, true);
    let status = pred.string(entry, "status", here, false);
    let run = pred.string(entry, "run", here, false);
    let url = pred.string(entry, "url", here, false);

    check_button_action(pred, here, [status.as_ref(), run.as_ref(), url.as_ref()]);

    let side_text = pred.string(entry, "side", here, false);
    let side = pred
        .one_of(
            side_text.as_deref(),
            &["left", "right"],
            &format!("{here}.side"),
        )
        .unwrap_or("right");

    let (Some(id), Some(label)) = (
        id.filter(|sval| !sval.is_empty()),
        label.filter(|sval| !sval.is_empty()),
    ) else {
        return None;
    };
    let mut button = Obj::new();
    button.insert("id".into(), id.into());
    button.insert("label".into(), label.into());
    button.insert("side".into(), side.into());

    for (key, value) in [("status", status), ("run", run), ("url", url)] {
        if let Some(val) = value.filter(|val| !val.is_empty()) {
            button.insert(key.into(), val.into());
        }
    }

    Some(Value::Object(button))
}

/// Report a repeated button id and remember the ones seen so far.
fn record_button_id(
    pred: &mut Problems,
    id: Option<&String>,
    here: &str,
    seen: &mut HashSet<String>,
) {
    let Some(id) = id.filter(|text| !text.is_empty()) else {
        return;
    };

    if seen.contains(id) {
        pred.add(
            &format!("{here}.id"),
            &format!("duplicate button id '{id}'"),
        );
    }

    seen.insert(id.clone());
}

/// A button needs exactly one of run or url, or at least a status.
fn check_button_action(pred: &mut Problems, here: &str, actions: [Option<&String>; 3]) {
    let [status, run, url] = actions.map(|value| value.filter(|text| !text.is_empty()));

    if run.is_some() && url.is_some() {
        pred.add(here, "set run or url, not both");
    }

    if status.is_none() && run.is_none() && url.is_none() && !pred.partial {
        pred.add(here, "set run, url or status");
    }
}
