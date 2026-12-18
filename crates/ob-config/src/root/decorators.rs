//! `decorators`: the sidebar decorator commands and which lists they apply to.

use crate::js::{Obj, stringify};
use crate::problems::Problems;
use serde_json::{Value, json};

const DECORATOR_KEYS: &[&str] = &[
    "id",
    "run",
    "timeout-seconds",
    "refresh-seconds",
    "groups",
    "lists",
];

const DECORATOR_LISTS: &[&str] = &["workspaces", "tickets", "prs"];

const DEFAULT_DECORATOR_TIMEOUT_SECONDS: i64 = 10;

const MAX_DECORATOR_TIMEOUT_SECONDS: f64 = 120.0;

const DEFAULT_DECORATOR_REFRESH_SECONDS: i64 = 60;

/// `parseDecorators`: the root `decorators` list, `None` when it is absent or names none.
/// An entry with a problem is left out and the problem reported, with the TypeScript text.
pub(super) fn parse_decorators(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let list = raw.filter(|val| !val.is_null())?;
    let Value::Array(list) = list else {
        pred.add(
            "decorators",
            "expected a list of { id, run, timeout-seconds?, refresh-seconds?, groups?, lists? }",
        );

        return None;
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<Value> = Vec::new();

    for (idx, entry) in list.iter().enumerate() {
        let at = format!("decorators[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&at, "expected a mapping with id and run");

            continue;
        };

        pred.unknown_keys(entry, DECORATOR_KEYS, &at);
        let id = pred.string(entry, "id", &at, true);
        let run = pred.string(entry, "run", &at, true);
        let timeout = pred
            .positive_int(
                entry,
                "timeout-seconds",
                &at,
                Some(MAX_DECORATOR_TIMEOUT_SECONDS),
            )
            .unwrap_or(DEFAULT_DECORATOR_TIMEOUT_SECONDS);
        let refresh = pred
            .positive_int(entry, "refresh-seconds", &at, None)
            .unwrap_or(DEFAULT_DECORATOR_REFRESH_SECONDS);
        let groups = pred.string_list(entry, "groups", &at);
        let listed = pred.string_list(entry, "lists", &at);
        let lists = decorator_lists(pred, listed, &at);

        let (Some(id), Some(run)) = (id, run) else {
            continue;
        };
        let mut chars = id.chars();
        let first = chars.next().is_some_and(|ch| ch.is_ascii_alphanumeric());
        let rest = chars.all(|ch| ch.is_ascii_alphanumeric() || ".-_".contains(ch));

        if !(first && rest) {
            pred.add(&format!("{at}.id"), &format!("expected letters, digits, '.', '_' or '-', starting with a letter or digit (got {})", stringify(&Value::String(id))));

            continue;
        }

        if seen.contains(&id) {
            pred.add(
                &format!("{at}.id"),
                &format!("'{id}' is already the id of another decorator"),
            );

            continue;
        }

        seen.push(id.clone());
        let mut spec = Obj::new();
        spec.insert("id".into(), id.into());
        spec.insert("run".into(), run.into());
        spec.insert("timeoutSeconds".into(), timeout.into());
        spec.insert("refreshSeconds".into(), refresh.into());

        if let Some(groups) = groups.filter(|group| !group.is_empty()) {
            spec.insert("groups".into(), json!(groups));
        }

        if let Some(lists) = lists {
            spec.insert("lists".into(), json!(lists));
        }

        out.push(Value::Object(spec));
    }

    (!out.is_empty()).then_some(Value::Array(out))
}

/// A decorator's `lists`: each one of `DECORATOR_LISTS`, once, and at least one; `None` (the default) when unset or wrong.
fn decorator_lists(pred: &mut Problems, raw: Option<Vec<String>>, at: &str) -> Option<Vec<String>> {
    let raw = raw?;

    if raw.is_empty() {
        pred.add(
            &format!("{at}.lists"),
            &format!("expected at least one of {}", DECORATOR_LISTS.join(", ")),
        );

        return None;
    }

    let mut lists: Vec<String> = Vec::new();

    for name in &raw {
        if !DECORATOR_LISTS.contains(&name.as_str()) {
            pred.add(
                &format!("{at}.lists"),
                &format!(
                    "expected {} (got {})",
                    DECORATOR_LISTS.join(", "),
                    stringify(&Value::String(name.clone()))
                ),
            );
        } else if lists.contains(name) {
            pred.add(&format!("{at}.lists"), &format!("'{name}' is listed twice"));
        } else {
            lists.push(name.clone());
        }
    }

    (lists.len() == raw.len()).then_some(lists)
}
