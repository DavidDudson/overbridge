//! Which editor "open in editor" runs and how it is told the line, pure over what the host found.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::client::SpawnRequest;

/// Take `+LINE FILE`.
const PLUS_LINE: [&str; 6] = ["vi", "vim", "nvim", "nano", "emacs", "kak"];
/// Take `FILE:LINE`.
const COLON_LINE: [&str; 2] = ["hx", "helix"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("no editor: set `editor` in config.yml, VISUAL or EDITOR, or install hx")]
pub struct NoEditor;

fn program_of(words: &[String]) -> &str {
    words
        .first()
        .and_then(|word| Path::new(word).file_name())
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

/// `command` is the chosen editor, arguments and all.
///
/// # Errors
/// [`NoEditor`] when none was chosen.
pub fn editor_argv(
    command: Option<&str>,
    file: &Path,
    line: Option<u32>,
) -> Result<Vec<String>, NoEditor> {
    let mut words: Vec<String> = command
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    if words.is_empty() {
        return Err(NoEditor);
    }
    let target = file.to_string_lossy().into_owned();
    let program = program_of(&words).to_owned();
    match line {
        Some(line) if COLON_LINE.contains(&program.as_str()) => {
            words.push(format!("{target}:{line}"));
        }
        Some(line) if PLUS_LINE.contains(&program.as_str()) => {
            words.push(format!("+{line}"));
            words.push(target);
        }
        _ => words.push(target),
    }
    Ok(words)
}

/// With a truecolor terminal.
#[must_use]
pub fn editor_request(argv: Vec<String>, cwd: PathBuf, columns: u16, rows: u16) -> SpawnRequest {
    SpawnRequest {
        argv,
        env: BTreeMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ]),
        cwd,
        columns,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    type Case = (
        Option<&'static str>,
        Option<u32>,
        Result<Vec<String>, NoEditor>,
    );

    #[test]
    fn the_editor_is_told_the_line_its_own_way() {
        let cases: [Case; 7] = [
            (Some("hx"), Some(42), Ok(words(&["hx", "src/main.rs:42"]))),
            (Some("hx"), None, Ok(words(&["hx", "src/main.rs"]))),
            (
                Some("nvim"),
                Some(7),
                Ok(words(&["nvim", "+7", "src/main.rs"])),
            ),
            (
                Some("/usr/bin/nano -w"),
                Some(7),
                Ok(words(&["/usr/bin/nano", "-w", "+7", "src/main.rs"])),
            ),
            (Some("code"), Some(7), Ok(words(&["code", "src/main.rs"]))),
            (Some("  "), Some(1), Err(NoEditor)),
            (None, Some(1), Err(NoEditor)),
        ];
        for (command, line, expected) in cases {
            let argv = editor_argv(command, Path::new("src/main.rs"), line);
            assert_eq!(argv, expected, "{command:?} {line:?}");
        }
    }

    #[test]
    fn the_editor_gets_a_truecolor_terminal_in_the_workspace() {
        let request = editor_request(vec!["hx".to_owned()], PathBuf::from("/work"), 100, 30);
        assert_eq!(
            (
                request.env.get("TERM").cloned(),
                request.env.get("COLORTERM").cloned(),
                request.columns,
                request.rows
            ),
            (
                Some("xterm-256color".to_owned()),
                Some("truecolor".to_owned()),
                100,
                30
            )
        );
    }
}
