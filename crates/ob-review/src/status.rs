//! `overbridge review status <dir>`: which panel reviewers have written output. A missing or unreadable plan is `overbridge: <message>`, exit 1.

use std::path::Path;

use serde_json::{Value, json};

use ob_cmd::{Exit, Io};

use super::reviewers::LocalReviewer;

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
pub(super) fn expected(
    plan: &serde_json::Map<String, Value>,
    local: &[LocalReviewer],
) -> Option<Vec<String>> {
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

    names.extend(
        local
            .iter()
            .filter(|one| truthy(plan.get(one.id)))
            .map(|one| one.name.to_owned()),
    );

    Some(names)
}

/// Whether `<dir>/<name>.json` exists and is not empty.
fn written(dir: &Path, name: &str) -> bool {
    std::fs::metadata(dir.join(format!("{name}.json"))).is_ok_and(|meta| meta.len() > 0)
}

/// The JSON `review status` prints, or why there is none.
pub(super) fn status_text(dir: &Path, local: &[LocalReviewer]) -> Result<String, String> {
    let shown = dir.display();
    let file = dir.join("plan.json");
    let rerun = format!("rerun `overbridge review plan --out {shown}`");

    if !file.exists() {
        return Err(format!(
            "no plan.json in {shown}: run `overbridge review plan --out {shown}` first"
        ));
    }
    let raw = std::fs::read_to_string(&file)
        .map_err(|why| format!("{} cannot be read ({why}): {rerun}", file.display()))?;
    let plan: Value = serde_json::from_str(&raw)
        .map_err(|why| format!("{} is not valid JSON ({why}): {rerun}", file.display()))?;
    let names = plan
        .as_object()
        .and_then(|plan| expected(plan, local))
        .ok_or_else(|| format!("{} is not a plan object: {rerun}", file.display()))?;
    let done: Vec<&String> = names.iter().filter(|name| written(dir, name)).collect();
    let pending: Vec<&String> = names.iter().filter(|name| !written(dir, name)).collect();
    let complete = !names.is_empty() && pending.is_empty();

    Ok(
        json!({ "expected": names, "done": done, "pending": pending, "complete": complete })
            .to_string(),
    )
}

pub(super) fn run(args: &[&str], local: &[LocalReviewer], io: &mut Io<'_>) -> Exit {
    let [dir] = args else {
        return super::usage(io);
    };

    if dir.starts_with('-') {
        return super::usage(io);
    }
    let text = match status_text(Path::new(dir), local) {
        Ok(text) => text,
        Err(why) => return super::fail(io, &why),
    };

    match writeln!(io.out, "{text}") {
        Ok(()) => Exit::Code(0),
        Err(_) => Exit::Code(1),
    }
}
