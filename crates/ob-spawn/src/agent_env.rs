//! The parent-session markers an agent must not inherit.
//!
//! An agent inheriting them acts as a child session: no transcript, and it may talk to the parent's socket. Every
//! agent, session host and server spawn drops them via [`scrub_command`]; what overbridge sets after wins.

use std::collections::BTreeMap;
use std::process::Command;

const MARKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
];

/// Auth, provider and config variables (`CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CONFIG_DIR`) and overbridge's own
/// (`CLAUDE_CODE_TMPDIR`, `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE`) are not markers.
#[must_use]
pub fn is_session_marker(name: &str) -> bool {
    MARKERS.contains(&name)
        || name.starts_with("CLAUDE_CODE_MESSAGING_")
        || name.starts_with("CLAUDE_CODE_CHILD_")
}

/// Drops the markers from `env`; returns the names dropped.
pub fn scrub_env(env: &mut BTreeMap<String, String>) -> Vec<String> {
    let gone: Vec<String> = env
        .keys()
        .filter(|name| is_session_marker(name))
        .cloned()
        .collect();

    for name in &gone {
        env.remove(name);
    }

    gone
}

/// The window inside Overbridge.app, set by its launcher for that one launch: no child keeps it.
pub const APP_WINDOW_VAR: &str = "OB_GUI_APP_BIN";

/// Removes the markers this process holds from what `command` starts with. Call before any `env`/`envs` that sets one
/// on purpose.
pub fn scrub_command(command: &mut Command) -> &mut Command {
    for (name, _value) in std::env::vars_os() {
        if name.to_str().is_some_and(is_session_marker) {
            command.env_remove(name);
        }
    }

    command.env_remove(APP_WINDOW_VAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("CLAUDECODE", true)]
    #[case("CLAUDE_PID", true)]
    #[case("CLAUDE_EFFORT", true)]
    #[case("CLAUDE_CODE_CHILD_SESSION", true)]
    #[case("CLAUDE_CODE_CHILD_NOTES_DIR", true)]
    #[case("CLAUDE_CODE_SESSION_ID", true)]
    #[case("CLAUDE_CODE_MESSAGING_SOCKET", true)]
    #[case("CLAUDE_CODE_MESSAGING_TOKEN", true)]
    #[case("CLAUDE_CODE_MESSAGING_FUTURE", true)]
    #[case("CLAUDE_CODE_ENTRYPOINT", true)]
    #[case("CLAUDE_CODE_TMPDIR", false)]
    #[case("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE", false)]
    #[case("CLAUDE_CODE_OAUTH_TOKEN", false)]
    #[case("CLAUDE_CONFIG_DIR", false)]
    #[case("OVERBRIDGE_NAME", false)]
    fn marker_names(#[case] name: &str, #[case] marker: bool) {
        assert_eq!(is_session_marker(name), marker);
    }

    #[test]
    fn scrub_env_keeps_what_is_deliberate() {
        let mut env: BTreeMap<String, String> = [
            ("CLAUDE_CODE_CHILD_SESSION", "1"),
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_MESSAGING_TOKEN", "x"),
            ("CLAUDE_CODE_TMPDIR", "/t"),
            ("CLAUDE_CODE_EXPERIMENTAL_CODE_MODE", "1"),
            ("OVERBRIDGE_NAME", "w"),
            ("PATH", "/bin"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let gone = scrub_env(&mut env);

        assert_eq!(
            gone,
            [
                "CLAUDECODE",
                "CLAUDE_CODE_CHILD_SESSION",
                "CLAUDE_CODE_MESSAGING_TOKEN"
            ]
        );
        assert_eq!(
            env.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE",
                "CLAUDE_CODE_TMPDIR",
                "OVERBRIDGE_NAME",
                "PATH"
            ]
        );
    }
}
