//! What the PTY host reads from the root `config.yml`: how much scrollback each session keeps.

use std::path::Path;

use serde_json::Value;

/// Scrollback kept per session when the config says nothing: the screen a late client replays.
pub const DEFAULT_SCROLLBACK: usize = 1 << 20;

/// Most scrollback a session keeps: half of what a frame decoder accepts, so the replay and the modes after it always fit one frame.
const MAX_SCROLLBACK: usize = ob_frame::DEFAULT_MAX_PAYLOAD / 2;

/// The scrollback in bytes from the parsed root layers (`pty.scrollback-kib`), or the default when it is unset; never over the most one replay frame carries.
#[must_use]
pub fn scrollback_bytes(layers: &Value) -> usize {
    layers
        .get("pty")
        .and_then(|block| block.get("scrollbackKib"))
        .and_then(Value::as_u64)
        .and_then(|kib| kib.checked_mul(1024))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .map_or(DEFAULT_SCROLLBACK, |bytes| bytes.min(MAX_SCROLLBACK))
}

/// The scrollback from `<root>/config.yml`; a missing or unreadable file means the default.
#[must_use]
pub fn load_scrollback(root: &Path) -> usize {
    ob_config::load_root_layers(&root.join("config.yml")).map_or(DEFAULT_SCROLLBACK, |layers| {
        scrollback_bytes(layers.to_json())
    })
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::unset(json!({}), 1_048_576)]
    #[case::set(json!({ "pty": { "scrollbackKib": 64 } }), 65_536)]
    #[case::over_a_frame(json!({ "pty": { "scrollbackKib": 1_000_000 } }), 8_388_608)]
    #[case::block_without_key(json!({ "pty": {} }), 1_048_576)]
    #[case::not_a_number(json!({ "pty": { "scrollbackKib": "big" } }), 1_048_576)]
    fn the_config_sets_the_scrollback_cap(#[case] layers: Value, #[case] want: usize) {
        assert_eq!(scrollback_bytes(&layers), want);
    }

    #[test]
    fn a_root_file_with_the_key_is_read_and_one_without_is_not() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.yml"), "pty:\n  scrollback-kib: 8\n").unwrap();
        assert_eq!(load_scrollback(dir.path()), 8192, "from the file");

        let empty = tempfile::tempdir().unwrap();
        assert_eq!(load_scrollback(empty.path()), DEFAULT_SCROLLBACK, "no file");
    }
}
