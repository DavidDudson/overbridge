//! The `apps` list of a config layer: each entry's id, start command, ports and readiness check.

use crate::js::{Obj, def, fmt_num, put, whole};
use crate::problems::Problems;
use crate::repo_buttons::check_app_id;
use serde_json::Value;
use std::collections::HashSet;

const APP_KEYS: &[&str] = &[
    "id", "label", "dir", "start", "stop", "prepare", "ports", "ready", "open", "when",
];
const APP_WHEN: &[&str] = &["always", "feature-branch"];

fn port_ok(val: &Value) -> bool {
    whole(val).is_some_and(|func| (1.0..=65535.0).contains(&func))
}

pub(super) fn apps(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(apps) = def(raw, "apps") else { return };
    let Value::Array(apps) = apps else {
        pred.add("apps", "expected a list");

        return;
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Value> = Vec::new();

    for (idx, entry) in apps.iter().enumerate() {
        let path = format!("apps[{idx}]");
        let Value::Object(entry) = entry else {
            pred.add(&path, "expected a mapping");

            continue;
        };
        let before = pred.list.len();

        if let Some(app) = validate_app(entry, &path, pred) {
            let id = app
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();

            if seen.contains(&id) {
                pred.add(&format!("{path}.id"), &format!("duplicate app id '{id}'"));
            }

            seen.insert(id);

            if pred.list.len() == before {
                out.push(app);
            }
        }
    }

    put(config, "apps", Value::Array(out));
}

fn validate_app(entry: &Obj, path: &str, pred: &mut Problems) -> Option<Value> {
    pred.unknown_keys(entry, APP_KEYS, path);
    let id = pred.string(entry, "id", path, true);

    check_app_id(pred, id.as_ref(), path);

    let start = pred.string(entry, "start", path, true);
    let label = pred.string(entry, "label", path, false);
    let dir = pred.string(entry, "dir", path, false);
    let prepare = pred.string(entry, "prepare", path, false);
    let stop = def(entry, "stop").and_then(|_| pred.string(entry, "stop", path, false));
    let ports = parse_ports(pred, entry, path);
    let ready = parse_ready(pred, entry, path);
    let open = parse_open(pred, entry, path);
    let when_text = pred.string(entry, "when", path, false);
    let when = pred
        .one_of(when_text.as_deref(), APP_WHEN, &format!("{path}.when"))
        .unwrap_or("always");
    let ready_url = ready.as_ref().and_then(|res| {
        (res["kind"] == "http").then(|| res["url"].as_str().unwrap_or_default().to_owned())
    });
    let commands = [
        start.as_deref(),
        stop.as_deref(),
        prepare.as_deref(),
        ready_url.as_deref(),
    ];

    check_port_placeholder(pred, path, ports.is_empty(), commands);

    if ready
        .as_ref()
        .is_some_and(|res| res["kind"] == "tcp" && !res.contains_key("port"))
        && ports.is_empty()
    {
        pred.add(&format!("{path}.ready.tcp"), "{port} needs ports");
    }

    let (Some(id), Some(start)) = (
        id.filter(|sval| !sval.is_empty()),
        start.filter(|sval| !sval.is_empty()),
    ) else {
        return None;
    };
    let mut app = Obj::new();
    app.insert("id".into(), id.clone().into());
    app.insert("label".into(), label.unwrap_or(id).into());
    app.insert("dir".into(), dir.unwrap_or_else(|| ".".into()).into());
    app.insert("start".into(), start.into());
    app.insert("ports".into(), Value::Array(ports));
    app.insert("open".into(), open.into());
    app.insert("when".into(), when.into());

    for (key, value) in [("stop", stop), ("prepare", prepare)] {
        if let Some(val) = value.filter(|val| !val.is_empty()) {
            app.insert(key.into(), val.into());
        }
    }

    if let Some(ready) = ready {
        app.insert("ready".into(), Value::Object(ready));
    }

    Some(Value::Object(app))
}

/// Ports must be a duplicate-free list of valid ports; anything else is reported and dropped.
fn parse_ports(pred: &mut Problems, entry: &Obj, path: &str) -> Vec<Value> {
    let Some(val) = entry.get("ports") else {
        return Vec::new();
    };

    match val {
        Value::Array(items) if items.iter().all(port_ok) => {
            let unique: HashSet<String> = items
                .iter()
                .filter_map(|val| whole(val).map(fmt_num))
                .collect();

            if unique.len() == items.len() {
                return items.clone();
            }

            pred.add(&format!("{path}.ports"), "duplicate port");
        }
        Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_) => pred.add(
            &format!("{path}.ports"),
            "expected a list of ports (1-65535)",
        ),
    }

    Vec::new()
}

/// The `open` flag, false when unset or not a boolean.
fn parse_open(pred: &mut Problems, entry: &Obj, path: &str) -> bool {
    let Some(val) = entry.get("open") else {
        return false;
    };

    val.as_bool().unwrap_or_else(|| {
        pred.add(&format!("{path}.open"), "expected true or false");

        false
    })
}

/// Commands that use `{port}` need at least one declared port.
fn check_port_placeholder(
    pred: &mut Problems,
    path: &str,
    ports_empty: bool,
    commands: [Option<&str>; 4],
) {
    let uses_port = commands
        .iter()
        .any(|sval| sval.is_some_and(|sval| sval.contains("{port}")));

    if uses_port && ports_empty {
        pred.add(
            &format!("{path}.ports"),
            "required when a command or ready url uses {port}",
        );
    }
}

fn parse_ready(pred: &mut Problems, entry: &Obj, path: &str) -> Option<Obj> {
    let res = def(entry, "ready")?;
    let here = format!("{path}.ready");
    let Value::Object(res) = res else {
        pred.add(&here, "expected a mapping with http or tcp");

        return None;
    };

    pred.unknown_keys(res, &["http", "tcp"], &here);

    if res.contains_key("http") == res.contains_key("tcp") {
        pred.add(&here, "set exactly one of http or tcp");

        return None;
    }

    if res.contains_key("http") {
        return pred.string(res, "http", &here, true).map(|url| {
            Obj::from_iter([
                ("kind".to_owned(), "http".into()),
                ("url".to_owned(), url.into()),
            ])
        });
    }

    let tcp = &res["tcp"];

    if tcp.as_str() == Some("{port}") || tcp.as_bool() == Some(true) {
        Some(Obj::from_iter([("kind".to_owned(), "tcp".into())]))
    } else if port_ok(tcp) {
        Some(Obj::from_iter([
            ("kind".to_owned(), "tcp".into()),
            ("port".to_owned(), tcp.clone()),
        ]))
    } else {
        pred.add(
            &format!("{here}.tcp"),
            "expected a port number or \"{port}\"",
        );

        None
    }
}
