use ob_config::key_owner;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingPane {
    Sidebar,
    Tickets,
    Prs,
    /// The desktop window's chords.
    Window,
}

impl BindingPane {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Sidebar => "sidebar",
            Self::Tickets => "tickets",
            Self::Prs => "prs",
            Self::Window => "gui",
        }
    }
}

/// One of `run` (a `sh -c` command) or `send` (text to an agent's inbox).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub key: String,
    pub label: String,
    pub run: Option<String>,
    pub send: Option<String>,
    /// Window only: one of its own chords to press.
    pub press: Option<String>,
    /// Ask for one line of text first.
    pub prompt: Option<String>,
    /// `send` only: the tab to send to, instead of the row's own workspace.
    pub to: Option<String>,
}

/// One printable ASCII character, not a space.
#[must_use]
pub fn is_binding_key(key: &str) -> bool {
    let mut letters = key.chars();

    matches!((letters.next(), letters.next()), (Some('!'..='~'), None))
}

fn text(entry: &serde_json::Map<String, Value>, name: &str) -> Option<String> {
    entry.get(name).and_then(Value::as_str).map(str::to_owned)
}

/// Keys the pane uses itself are left out; config order.
#[must_use]
pub fn pane_bindings(bindings: Option<&Value>, pane: BindingPane) -> Vec<KeyBinding> {
    let Some(Value::Object(keys)) = bindings.and_then(|all| all.get(pane.name())) else {
        return Vec::new();
    };

    keys.iter()
        .filter(|(key, _)| key_owner(pane.name(), key).is_none())
        .filter_map(|(key, entry)| {
            let entry = entry.as_object()?;

            Some(KeyBinding {
                key: key.clone(),
                label: text(entry, "label")?,
                run: text(entry, "run"),
                send: text(entry, "send"),
                press: text(entry, "press"),
                prompt: text(entry, "prompt"),
                to: text(entry, "to"),
            })
        })
        .collect()
}

#[must_use]
pub fn binding_for<'a>(list: &'a [KeyBinding], key: &str) -> Option<&'a KeyBinding> {
    list.iter().find(|binding| binding.key == key)
}
