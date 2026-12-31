use crate::js::Obj;
use crate::problems::Problems;
use serde_json::Value;
use std::collections::HashSet;

const BUTTON_KEYS: &[&str] = &["id", "label", "status", "run", "url", "side"];

/// An id must start with a letter or digit and use only those, `.`, `_` and `-`.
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

const LAYOUT_KEYS: &[&str] = &["id", "off"];

/// `button-layout`: the order buttons show in and the ones that don't. It names ids only, so it can't run anything.
pub(crate) fn validate_layout(pred: &mut Problems, raw: &Value) -> Vec<(String, bool)> {
    let Value::Array(entries) = raw else {
        pred.add("button-layout", "expected a list");

        return Vec::new();
    };

    entries
        .iter()
        .enumerate()
        .filter_map(|(idx, entry)| {
            let here = format!("button-layout[{idx}]");
            let Value::Object(entry) = entry else {
                pred.add(&here, "expected a mapping");

                return None;
            };
            pred.unknown_keys(entry, LAYOUT_KEYS, &here);
            let id = pred.string(entry, "id", &here, true);
            let off = pred.bool(entry, "off", &here).unwrap_or(false);

            id.map(|id| (id, off))
        })
        .collect()
}

/// The buttons `layout` shows: those it names in its order, then the rest as configured.
pub(crate) fn laid_out(buttons: &[Value], layout: &[(String, bool)]) -> Vec<Value> {
    let place = |button: &Value| {
        let id = button.get("id").and_then(Value::as_str);

        layout
            .iter()
            .position(|(named, _)| Some(named.as_str()) == id)
    };
    let mut shown: Vec<(usize, &Value)> = buttons
        .iter()
        .filter_map(|button| {
            // An unnamed button takes the place past the end, where no entry turns it off.
            let at = place(button).unwrap_or(layout.len());

            layout
                .get(at)
                .is_none_or(|(_, off)| !off)
                .then_some((at, button))
        })
        .collect();
    shown.sort_by_key(|(at, _)| *at);

    shown
        .into_iter()
        .map(|(_, button)| button.clone())
        .collect()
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
