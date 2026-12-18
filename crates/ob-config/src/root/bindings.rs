//! `bindings`: key bindings per pane.

use crate::js::{Obj, def, js_keys};
use crate::problems::Problems;
use serde_json::Value;

/// The panes a key binding can live in (`BINDING_PANES` in `src/binding-types.ts`).
const BINDING_PANES: &[&str] = &["sidebar", "tickets", "prs"];

/// The keys of one binding.
const BINDING_FIELDS: &[&str] = &["label", "run", "send", "prompt", "to"];

/// A key a binding may take: one printable ASCII character, not a space (`isBindingKey`).
fn is_binding_key(key: &str) -> bool {
    let mut chars = key.chars();

    matches!((chars.next(), chars.next()), (Some(ch), None) if ch.is_ascii_graphic())
}

/// One binding at `here`: `{ label, run | send, prompt?, to? }`, as `parseBinding` checks it. `None` when it is not
/// usable (a problem is recorded for it).
fn parse_binding(pred: &mut Problems, spec: &Obj, here: &str) -> Option<Value> {
    pred.unknown_keys(spec, BINDING_FIELDS, here);
    let label = pred.string(spec, "label", here, true);
    let run = pred.string(spec, "run", here, false);
    let send = pred.string(spec, "send", here, false);
    let prompt = pred.string(spec, "prompt", here, false);
    let to = pred.string(spec, "to", here, false);

    check_binding_action(pred, spec, here, run.as_ref(), send.as_ref());
    check_binding_target(pred, here, send.as_ref(), to.as_ref());

    let label = label?;

    if run.is_some() == send.is_some() {
        return None;
    }

    let mut binding = Obj::new();
    binding.insert("label".into(), label.into());

    // exactly one of run and send is set here
    for (key, value) in [("run", run), ("send", send), ("prompt", prompt), ("to", to)] {
        if let Some(text) = value {
            binding.insert(key.into(), text.into());
        }
    }

    Some(Value::Object(binding))
}

/// A binding sets run or send, and a send may not start with `!`.
fn check_binding_action(
    pred: &mut Problems,
    spec: &Obj,
    here: &str,
    run: Option<&String>,
    send: Option<&String>,
) {
    if run.is_some() && send.is_some() {
        pred.add(here, "set run or send, not both");
    } else if def(spec, "run").is_none() && def(spec, "send").is_none() {
        pred.add(here, "needs run or send");
    }

    // a leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees
    if send.is_some_and(|state| state.starts_with('!')) {
        pred.add(
            &format!("{here}.send"),
            "may not start with '!': it would run a shell command outside the guard",
        );
    }
}

/// Only a send binding has a target, and it names an orchestration tab.
fn check_binding_target(
    pred: &mut Problems,
    here: &str,
    send: Option<&String>,
    to: Option<&String>,
) {
    if to.is_some() && send.is_none() {
        pred.add(&format!("{here}.to"), "only a send binding has a target");
    } else if to.is_some_and(|ticket| !ticket.starts_with('@')) {
        pred.add(
            &format!("{here}.to"),
            "expected an orchestration tab such as @root",
        );
    }
}

/// `bindings`: per pane, a key of one printable character mapped to `{ label, run | send, prompt?, to? }`.
/// Only the shape is checked, as in `parseBindings`; a clash with a pane's own keys is checked by the panes.
/// `None` when the block is absent or binds nothing.
pub(super) fn parse_bindings(pred: &mut Problems, raw: Option<&Value>) -> Option<Value> {
    let raw = raw.filter(|result| !result.is_null())?;
    let Value::Object(raw) = raw else {
        pred.add(
            "bindings",
            &format!(
                "expected a mapping of pane ({}) to key bindings",
                BINDING_PANES.join(", ")
            ),
        );

        return None;
    };

    pred.unknown_keys(raw, BINDING_PANES, "bindings");
    let mut out = Obj::new();

    for pane in BINDING_PANES {
        let Some(keys) = def(raw, pane) else {
            continue;
        };
        let at = format!("bindings.{pane}");
        let Value::Object(keys) = keys else {
            pred.add(&at, "expected a mapping of key to { label, run or send }");

            continue;
        };
        let mut table = Obj::new();

        for key in js_keys(keys) {
            let here = format!("{at}.{key}");

            if !is_binding_key(key) {
                pred.add(&here, "a key is one printable character, such as N");

                continue;
            }

            let Value::Object(spec) = &keys[key.as_str()] else {
                pred.add(&here, "expected a mapping with label and run or send");

                continue;
            };

            if let Some(binding) = parse_binding(pred, spec, &here) {
                table.insert(key.clone(), binding);
            }
        }

        if !table.is_empty() {
            out.insert((*pane).into(), Value::Object(table));
        }
    }

    (!out.is_empty()).then_some(Value::Object(out))
}
