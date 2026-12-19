//! The tmux script `overbridge layout` prints (`layoutScript` in `src/tmux-layout.ts`) and the leader chord (`src/leader.ts`).

use crate::layout::{TabSpec, tab_fill};
use crate::tmux::{quote_all, strings};

/// Ctrl letters that are terminal control bytes; taking one would break every pane.
const CONTROL_LETTERS: [&str; 8] = ["c", "d", "z", "h", "i", "j", "l", "m"];

/// The leader chord: a modifier and `space` or one lowercase letter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leader {
    pub ctrl: bool,
    pub key: String,
}

impl Leader {
    /// The leader `text` names, or none when it is not `ctrl-` or `alt-` and `space` or a free letter.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_lowercase();
        let (modifier, key) = lower.split_once('-')?;
        let letter = key.len() == 1 && key.chars().all(|ch| ch.is_ascii_lowercase());

        if !(letter || key == "space") || !(modifier == "ctrl" || modifier == "alt") {
            return None;
        }

        let ctrl = modifier == "ctrl";

        if (ctrl && CONTROL_LETTERS.contains(&key)) || (!ctrl && key == "w") {
            return None;
        }

        Some(Self {
            ctrl,
            key: key.to_owned(),
        })
    }
}

pub(crate) fn quote_escaping(text: &str, escaped: &[char]) -> String {
    let mut out = String::from('"');

    for letter in text.chars() {
        if escaped.contains(&letter) {
            out.push('\\');
        }
        out.push(letter);
    }
    out.push('"');
    out
}

/// One argument in tmux's own command syntax: double quotes, escaping a backslash, a double quote and a dollar sign.
pub(crate) fn quote(text: &str) -> String {
    quote_escaping(text, &['\\', '"', '$'])
}

fn line(command: &[String]) -> String {
    command
        .iter()
        .map(|word| quote(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn open(session: &str, tab: &TabSpec, first: bool) -> Vec<String> {
    let mut command = if first {
        strings(&["new-session", "-d", "-s", session])
    } else {
        let mut add = strings(&["new-window", "-d", "-t"]);
        add.push(format!("{session}:"));
        add
    };

    command.extend(strings(&["-n", &tab.name, "-c", &tab.main.cwd]));
    command.push(quote_all(&tab.main.command));
    command
}

/// The tmux script for a fresh session: the first tab creates it, the others follow, then the first is selected.
///
/// Windows are addressed by index, which the server config's `base-index 0` makes the tab's position.
#[must_use]
pub fn render(session: &str, tabs: &[TabSpec]) -> String {
    if tabs.is_empty() {
        return String::new();
    }

    let mut commands = Vec::new();

    for (index, tab) in tabs.iter().enumerate() {
        commands.push(open(session, tab, index == 0));
        commands.extend(tab_fill(&format!("{session}:{index}"), tab));
    }
    commands.push(strings(&["select-window", "-t", &format!("{session}:0")]));

    let mut text = commands
        .iter()
        .map(|command| line(command))
        .collect::<Vec<_>>()
        .join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case("ctrl-space", Some((true, "space")))]
    #[case(" ALT-X ", Some((false, "x")))]
    #[case("ctrl-q", Some((true, "q")))]
    #[case("ctrl-c", None)]
    #[case("alt-w", None)]
    #[case("alt-W1", None)]
    #[case("super-a", None)]
    #[case("ctrl-", None)]
    #[case("space", None)]
    fn a_leader_is_ctrl_or_alt_and_a_free_key(
        #[case] text: &str,
        #[case] want: Option<(bool, &str)>,
    ) {
        assert_eq!(
            Leader::parse(text),
            want.map(|(ctrl, key)| Leader {
                ctrl,
                key: key.to_owned()
            })
        );
    }

    #[test]
    fn no_tabs_make_no_script() {
        assert_eq!(render("ob", &[]), "");
    }

    #[test]
    fn tmux_quotes_backslash_quote_and_dollar() {
        assert_eq!(quote(r#"a\"$b"#), r#""a\\\"\$b""#);
    }
}
