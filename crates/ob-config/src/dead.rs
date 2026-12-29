//! Root keys nothing reads. An old config still loads, and `config check` names them.

use serde_json::Value;

const DEAD_KEYS: &[&str] = &["tmux-conf", "mux", "sidebar-run", "bindings.sidebar"];

/// The dead keys the root config's text still sets, as dotted paths.
pub fn dead_keys(raw: &Value) -> impl Iterator<Item = &'static str> + '_ {
    DEAD_KEYS.iter().copied().filter(move |key| {
        key.split('.')
            .try_fold(raw, |node, part| node.get(part))
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::dead_keys;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn only_the_dead_keys_set_are_named() {
        let raw = json!({ "mux": {}, "bindings": { "sidebar": {}, "prs": {} }, "agent": "claude" });

        assert_eq!(
            dead_keys(&raw).collect::<Vec<_>>(),
            ["mux", "bindings.sidebar"]
        );
    }
}
