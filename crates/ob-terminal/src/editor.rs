//! Which editor "open in editor" runs and how it is told the line, as pure functions of what the host found.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::client::SpawnRequest;

/// Editors that take `+LINE FILE`.
const PLUS_LINE: [&str; 6] = ["vi", "vim", "nvim", "nano", "emacs", "kak"];
/// Editors that take `FILE:LINE`.
const COLON_LINE: [&str; 2] = ["hx", "helix"];

/// What the host found on the machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSetup {
    /// The editor to run when it is installed.
    pub preferred: String,
    /// Whether `preferred` is on `PATH`.
    pub preferred_found: bool,
    /// `$VISUAL`.
    pub visual: Option<String>,
    /// `$EDITOR`.
    pub editor: Option<String>,
}

impl EditorSetup {
    /// Helix when installed, else whatever the user's environment names.
    #[must_use]
    pub fn helix(preferred_found: bool, visual: Option<String>, editor: Option<String>) -> Self {
        Self {
            preferred: "hx".to_owned(),
            preferred_found,
            visual,
            editor,
        }
    }
}

/// Neither the preferred editor nor `VISUAL` or `EDITOR` names a program.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("no editor: {preferred} is not installed and neither VISUAL nor EDITOR is set")]
pub struct NoEditor {
    preferred: String,
}

fn program_of(words: &[String]) -> &str {
    words
        .first()
        .and_then(|word| Path::new(word).file_name())
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

fn named(value: Option<&String>) -> Option<Vec<String>> {
    let words: Vec<String> = value?.split_whitespace().map(str::to_owned).collect();
    (!words.is_empty()).then_some(words)
}

/// The command that opens `file` at `line`.
///
/// # Errors
/// [`NoEditor`] when nothing is installed or configured.
pub fn editor_argv(
    setup: &EditorSetup,
    file: &Path,
    line: Option<u32>,
) -> Result<Vec<String>, NoEditor> {
    let mut words = if setup.preferred_found {
        vec![setup.preferred.clone()]
    } else {
        named(setup.visual.as_ref())
            .or_else(|| named(setup.editor.as_ref()))
            .ok_or_else(|| NoEditor {
                preferred: setup.preferred.clone(),
            })?
    };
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

/// The request that runs `argv` in `cwd` with a terminal that does truecolor.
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

    fn setup(found: bool, visual: Option<&str>, editor: Option<&str>) -> EditorSetup {
        EditorSetup::helix(found, visual.map(str::to_owned), editor.map(str::to_owned))
    }

    fn argv(setup: &EditorSetup, line: Option<u32>) -> Result<Vec<String>, NoEditor> {
        editor_argv(setup, Path::new("src/main.rs"), line)
    }

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_editor_is_chosen_and_told_the_line_its_own_way() {
        let cases = [
            (
                setup(true, Some("vim"), None),
                Some(42),
                Ok(words(&["hx", "src/main.rs:42"])),
            ),
            (
                setup(true, None, None),
                None,
                Ok(words(&["hx", "src/main.rs"])),
            ),
            (
                setup(false, Some("nvim"), Some("nano")),
                Some(7),
                Ok(words(&["nvim", "+7", "src/main.rs"])),
            ),
            (
                setup(false, None, Some("/usr/bin/nano -w")),
                Some(7),
                Ok(words(&["/usr/bin/nano", "-w", "+7", "src/main.rs"])),
            ),
            (
                setup(false, Some("  "), Some("code")),
                Some(7),
                Ok(words(&["code", "src/main.rs"])),
            ),
            (
                setup(false, None, Some("helix")),
                Some(3),
                Ok(words(&["helix", "src/main.rs:3"])),
            ),
            (
                setup(false, None, None),
                Some(1),
                Err(NoEditor {
                    preferred: "hx".to_owned(),
                }),
            ),
        ];
        for (setup, line, expected) in cases {
            assert_eq!(argv(&setup, line), expected, "{setup:?} {line:?}");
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
