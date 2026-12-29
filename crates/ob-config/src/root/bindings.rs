use crate::js::{Obj, def, js_keys};
use crate::problems::Problems;
use serde_json::Value;

const BINDING_PANES: &[&str] = &["tickets", "prs", "gui"];

const BINDING_FIELDS: &[&str] = &["label", "run", "send", "prompt", "to"];

/// The window has no line to prompt in, and alone can press its own chords.
const WINDOW_FIELDS: &[&str] = &["label", "run", "send", "press", "to"];

/// One printable ASCII character, not a space.
fn is_binding_key(key: &str) -> bool {
    let mut chars = key.chars();

    matches!((chars.next(), chars.next()), (Some(ch), None) if ch.is_ascii_graphic())
}

/// `{ label, run | send, prompt?, to? }`, or for the window `{ label, run | send | press, to? }`; `None` when
/// unusable, with a problem recorded.
fn parse_binding(pred: &mut Problems, spec: &Obj, here: &str, window: bool) -> Option<Value> {
    let fields = if window {
        WINDOW_FIELDS
    } else {
        BINDING_FIELDS
    };
    pred.unknown_keys(spec, fields, here);
    let label = pred.string(spec, "label", here, true);
    let run = pred.string(spec, "run", here, false);
    let send = pred.string(spec, "send", here, false);
    let prompt = fields
        .contains(&"prompt")
        .then(|| pred.string(spec, "prompt", here, false))
        .flatten();
    let press = window
        .then(|| pred.string(spec, "press", here, false))
        .flatten();
    let to = pred.string(spec, "to", here, false);

    check_binding_action(pred, spec, here, window, (run.as_ref(), send.as_ref()));
    check_binding_target(pred, here, send.as_ref(), to.as_ref());
    check_press(pred, here, press.as_deref());

    let label = label?;

    let actions = [run.is_some(), send.is_some(), press.is_some()];
    if actions.iter().filter(|set| **set).count() != 1 {
        return None;
    }

    let mut binding = Obj::new();
    binding.insert("label".into(), label.into());

    // Exactly one of run, send and press is set here.
    for (key, value) in [
        ("run", run),
        ("send", send),
        ("press", press),
        ("prompt", prompt),
        ("to", to),
    ] {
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
    window: bool,
    (run, send): (Option<&String>, Option<&String>),
) {
    let named: &[&str] = if window {
        &["run", "send", "press"]
    } else {
        &["run", "send"]
    };
    let set = named.iter().filter(|key| def(spec, key).is_some()).count();
    if set > 1 && window {
        pred.add(here, "set one of run, send and press");
    } else if run.is_some() && send.is_some() {
        pred.add(here, "set run or send, not both");
    } else if set == 0 {
        pred.add(
            here,
            if window {
                "needs run, send or press"
            } else {
                "needs run or send"
            },
        );
    }

    // A leading ! runs a shell command in the agent's own TUI, outside every tool call the guard sees.
    if send.is_some_and(|state| state.starts_with('!')) {
        pred.add(
            &format!("{here}.send"),
            "may not start with '!': it would run a shell command outside the guard",
        );
    }
}

/// A `press` names one of the window's own chords.
fn check_press(pred: &mut Problems, here: &str, press: Option<&str>) {
    if press.is_some_and(|chord| {
        !crate::window_keys::PRESSABLE
            .iter()
            .any(|(own, _)| *own == chord)
    }) {
        pred.add(
            &format!("{here}.press"),
            "expected one of the window's own chords, such as alt-w",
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

/// Per pane, a key of one printable character mapped to `{ label, run | send, prompt?, to? }`; under `gui` a chord
/// mapped to `{ label, run | send | press, to? }`.
///
/// Only the shape is checked; the panes check clashes with their own keys. `None` when absent or binding nothing.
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

    // The sidebar pane is gone: its table is accepted and ignored.
    let mut listed = raw.clone();
    listed.retain(|key, _| key != "sidebar");
    pred.unknown_keys(&listed, BINDING_PANES, "bindings");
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

        let window = *pane == "gui";

        for key in js_keys(keys) {
            let here = format!("{at}.{key}");

            if window && !crate::window_keys::is_window_chord(key) {
                pred.add(
                    &here,
                    "a key is a chord with ctrl, alt or super, such as alt-g",
                );

                continue;
            }
            if !window && !is_binding_key(key) {
                pred.add(&here, "a key is one printable character, such as N");

                continue;
            }

            let Value::Object(spec) = &keys[key.as_str()] else {
                pred.add(&here, "expected a mapping with label and run or send");

                continue;
            };

            if let Some(binding) = parse_binding(pred, spec, &here, window) {
                table.insert(key.clone(), binding);
            }
        }

        if !table.is_empty() {
            out.insert((*pane).into(), Value::Object(table));
        }
    }

    (!out.is_empty()).then_some(Value::Object(out))
}
