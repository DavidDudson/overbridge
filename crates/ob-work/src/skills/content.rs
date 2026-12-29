//! What an agent would obey but a reviewer would not see or should not pass: hidden characters, a download piped
//! into an interpreter and a switch that turns approvals off.

use super::{Pat, Problem, re};

/// A line-pattern rule. A line that holds `skills-lint: allow <id>` passes it: the mention is intended.
struct Command {
    id: &'static str,
    pattern: &'static str,
    message: &'static str,
}

const COMMANDS: [Command; 2] = [
    Command {
        id: "pipe-to-shell",
        pattern: r"(?i)\b(?:curl|wget|iwr|irm|invoke-webrequest|invoke-restmethod)\b.*[^|]\|\s*(?:(?:sudo|env)(?:\s+-\S+)*\s+)?(?:\S*/)?(?:sh|bash|zsh|dash|fish|node|perl|ruby|python[0-9.]*|iex|invoke-expression)\b",
        message: "pipes a download into a shell or interpreter",
    },
    Command {
        id: "permission-bypass",
        pattern: r"--dangerously-[a-z-]+|\bbypassPermissions\b|--yolo\b",
        message: "names a switch that turns approvals off",
    },
];

/// Zero-width, bidi-control, variation-supplement and tag characters.
const fn is_hidden(found: char) -> bool {
    matches!(
        found,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

const fn is_emoji(found: char) -> bool {
    matches!(found, '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
}

/// A variation selector or skin tone, which sits between an emoji and the joiner after it.
const fn is_modifier(found: char) -> bool {
    matches!(found, '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
}

/// The first hidden character of a line; a zero-width joiner between two emoji builds one emoji and is not one.
fn hidden(line: &str) -> Option<char> {
    let joins = |at: usize| {
        let before = line.get(..at).unwrap_or_default();
        let after = line.get(at..).unwrap_or_default().chars().nth(1);

        before
            .chars()
            .rev()
            .find(|found| !is_modifier(*found))
            .is_some_and(is_emoji)
            && after.is_some_and(is_emoji)
    };

    line.char_indices()
        .find(|&(at, found)| is_hidden(found) && !(found == '\u{200d}' && joins(at)))
        .map(|(_, found)| found)
}

/// Every content problem of one file, fenced code included.
pub(super) fn problems(file: &str, text: &str) -> Vec<Problem> {
    let commands: Vec<(Pat, &Command)> = COMMANDS
        .iter()
        .map(|command| (re(command.pattern), command))
        .collect();

    text.split('\n')
        .enumerate()
        .flat_map(|(idx, line)| {
            let number = idx.saturating_add(1);
            let unseen = hidden(line).map(|found| {
                Problem::at(
                    file,
                    number,
                    format!("hidden character U+{:04X}. Write it as an escape", u32::from(found)),
                )
            });
            let named = commands
                .iter()
                .filter(move |(pattern, command)| {
                    pattern.is_match(line)
                        && !line.contains(&format!("skills-lint: allow {}", command.id))
                })
                .map(move |(_, command)| {
                    Problem::at(
                        file,
                        number,
                        format!(
                            "{}. If intended, add \"skills-lint: allow {}\" to the line",
                            command.message, command.id
                        ),
                    )
                });

            unseen.into_iter().chain(named)
        })
        .collect()
}
