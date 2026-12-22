//! The parent-session markers an agent must not inherit.
//!
//! A Claude Code session exports a set of variables describing itself (`CLAUDE_CODE_CHILD_SESSION`, its messaging socket and
//! token, its session id...). A server or tab started from inside such a session keeps them, and every agent it launches then
//! believes it is a child session: it saves no transcript and may talk to the parent's socket. Every spawn of an agent, a session
//! host or a server drops them through [`scrub_command`]; what overbridge sets on purpose is applied after, so it wins.

use std::collections::BTreeMap;
use std::process::Command;

/// Names that describe the session that started this process.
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

/// Whether `name` is a variable of the parent session.
///
/// Auth, provider and config variables (`CLAUDE_CODE_OAUTH_TOKEN`, `CLAUDE_CONFIG_DIR`) and overbridge's own (`CLAUDE_CODE_TMPDIR`, `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE`) are not.
#[must_use]
pub fn is_session_marker(name: &str) -> bool {
    MARKERS.contains(&name)
        || name.starts_with("CLAUDE_CODE_MESSAGING_")
        || name.starts_with("CLAUDE_CODE_CHILD_")
}

/// Drop the parent-session markers from `env`; the names dropped.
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

/// Remove the parent-session markers this process holds from what `command` will start with.
///
/// Call it before the `env`/`envs` that set a marker on purpose.
pub fn scrub_command(command: &mut Command) -> &mut Command {
    for (name, _value) in std::env::vars_os() {
        if name.to_str().is_some_and(is_session_marker) {
            command.env_remove(name);
        }
    }

    command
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
