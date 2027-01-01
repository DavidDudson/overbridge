//! Claude Code's built-in commands and where the SDK view offers each. One a session lists and this
//! file does not name is sent as typed. Model, effort and plan mode have their own controls.

use ob_chat::SlashCommand;

/// The session commands with a control of their own: the command and the control's words.
pub const CONTROLS: [(&str, &str); 4] = [
    ("clear", "Clear conversation"),
    ("compact", "Compact conversation"),
    ("context", "Context usage"),
    ("usage", "Plan usage"),
];

/// Commands only the Claude Code view can run.
const TERMINAL: [&str; 17] = [
    "add-dir",
    "config",
    "exit",
    "export",
    "help",
    "hooks",
    "ide",
    "login",
    "logout",
    "memory",
    "permissions",
    "resume",
    "rewind",
    "status",
    "statusline",
    "terminal-setup",
    "theme",
];

/// Why a command cannot be run from the SDK view.
pub const ELSEWHERE: &str = "use the Claude Code view";

/// Whether `session` has its own command of this name, which then is the one meant.
fn added(name: &str, session: &[SlashCommand]) -> bool {
    session
        .iter()
        .any(|command| !command.builtin && command.name == name)
}

/// The name of the terminal-only command `draft` asks for.
#[must_use]
pub fn terminal_only(draft: &str, session: &[SlashCommand]) -> Option<&'static str> {
    let name = draft
        .trim_start()
        .strip_prefix('/')?
        .split_whitespace()
        .next()?;

    TERMINAL
        .into_iter()
        .find(|known| *known == name && !added(name, session))
}

/// One row of the type-ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub name: String,
    /// What it does, or why it cannot run here.
    pub detail: String,
}

/// The commands a `draft` that is still naming one could mean, at most `limit`: those it starts
/// before those it only appears in.
#[must_use]
pub fn completions(draft: &str, session: &[SlashCommand], limit: usize) -> Vec<Completion> {
    let Some(typed) = draft
        .strip_prefix('/')
        .filter(|typed| !typed.contains(char::is_whitespace))
    else {
        return Vec::new();
    };
    if session.is_empty() {
        return Vec::new();
    }
    let sent = session
        .iter()
        .filter(|command| !command.builtin || !TERMINAL.contains(&command.name.as_str()))
        .map(|command| (command.name.as_str(), command.description.as_str()));
    let elsewhere = TERMINAL
        .into_iter()
        .filter(|name| !added(name, session))
        .map(|name| (name, ELSEWHERE));
    let mut found: Vec<(&str, &str)> = sent
        .chain(elsewhere)
        .filter(|(name, _)| name.contains(typed))
        .collect();
    found.sort_by_key(|(name, _)| (!name.starts_with(typed), *name));

    found
        .into_iter()
        .take(limit)
        .map(|(name, detail)| Completion {
            name: name.to_owned(),
            detail: detail.lines().next().unwrap_or_default().to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::bare("/resume", Some("resume"))]
    #[case::with_words(" /config theme=dark", Some("config"))]
    #[case::session_command("/compact", None)]
    #[case::longer_name("/resume-work", None)]
    #[case::plain_words("resume", None)]
    fn only_a_terminal_command_is_held_back(#[case] draft: &str, #[case] want: Option<&str>) {
        assert_eq!(terminal_only(draft, &[]), want);
    }

    #[test]
    fn a_command_the_project_adds_wins_over_a_terminal_name() {
        let session = [SlashCommand {
            name: "status".to_owned(),
            description: "Ours".to_owned(),
            hint: String::new(),
            builtin: false,
        }];

        assert_eq!(
            (
                terminal_only("/status", &session),
                completions("/status", &session, 1)
                    .into_iter()
                    .map(|row| row.detail)
                    .collect::<Vec<_>>()
            ),
            (None, vec!["Ours".to_owned()])
        );
    }

    #[rstest]
    #[case::starts_first("/co", &[("compact", "Summarize"), ("config", ELSEWHERE), ("add-co", "Last")])]
    #[case::elsewhere("/rew", &[("rewind", ELSEWHERE)])]
    #[case::named_already("/compact now", &[])]
    #[case::no_slash("co", &[])]
    fn a_draft_naming_a_command_lists_what_it_could_mean(
        #[case] draft: &str,
        #[case] want: &[(&str, &str)],
    ) {
        let session = [
            ("add-co", "Last"),
            ("compact", "Summarize\nmore"),
            ("config", "Settings"),
        ]
        .map(|(name, description)| SlashCommand {
            name: name.to_owned(),
            description: description.to_owned(),
            hint: String::new(),
            builtin: name == "config",
        });

        let found = completions(draft, &session, 8);

        assert_eq!(
            found
                .iter()
                .map(|row| (row.name.as_str(), row.detail.as_str()))
                .collect::<Vec<_>>(),
            want
        );
    }
}
