//! `overbridge review status <dir>`: which reviewers of a panel have written their output (`src/review-status.ts`).
//!
//! A plan this port reads differently from JavaScript (a persona with no string name, a persona list that is not a list) and every error
//! are left to the TypeScript CLI, which words them.

use std::path::Path;

use serde_json::{Value, json};

use crate::{Exit, Io};

/// JavaScript's truthiness of a JSON value.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|found| found != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// The reviewer outputs a plan expects, in panel order. None for a plan whose personas are not a list of objects with a string name.
fn expected(plan: &serde_json::Map<String, Value>) -> Option<Vec<String>> {
    let mut names = Vec::new();

    match plan.get("personas") {
        None | Some(Value::Null) => {}
        Some(Value::Array(personas)) => {
            for persona in personas {
                names.push(persona.as_object()?.get("name")?.as_str()?.to_owned());
            }
        }
        Some(_) => return None,
    }

    if truthy(plan.get("codeReview")) {
        names.push("code-review".to_owned());
    }

    if truthy(plan.get("coderabbit")) {
        names.push("coderabbit-cli".to_owned());
    }

    Some(names)
}

/// Whether `<dir>/<name>.json` exists and is not empty.
fn written(dir: &Path, name: &str) -> bool {
    std::fs::metadata(dir.join(format!("{name}.json"))).is_ok_and(|meta| meta.len() > 0)
}

/// The JSON `review status` prints, or None when TypeScript has to answer.
pub(super) fn status_text(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join("plan.json")).ok()?;
    let plan: Value = serde_json::from_str(&raw).ok()?;
    let names = expected(plan.as_object()?)?;
    let done: Vec<&String> = names.iter().filter(|name| written(dir, name)).collect();
    let pending: Vec<&String> = names.iter().filter(|name| !written(dir, name)).collect();
    let complete = !names.is_empty() && pending.is_empty();

    Some(
        json!({ "expected": names, "done": done, "pending": pending, "complete": complete })
            .to_string(),
    )
}

pub(super) fn run(args: &[&str], io: &mut Io<'_>) -> Exit {
    let [dir] = args else {
        return Exit::Fallback;
    };

    if dir.starts_with('-') {
        return Exit::Fallback;
    }
    let Some(text) = status_text(Path::new(dir)) else {
        return Exit::Fallback;
    };

    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}
