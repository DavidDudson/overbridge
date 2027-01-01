//! Which editor opens a file in the terminal, and which IDE opens a workspace.

/// What can name the terminal editor. A blank value counts as unset.
#[derive(Debug, Clone, Copy, Default)]
pub struct TerminalEditor<'a> {
    /// The root `config.yml`'s `editor`.
    pub config: Option<&'a str>,
    pub visual: Option<&'a str>,
    pub editor: Option<&'a str>,
    /// Whether `hx` is on PATH.
    pub helix: bool,
}

/// What can name the IDE when no `ide` is configured. A blank value counts as unset.
#[derive(Debug, Clone, Copy, Default)]
pub struct IdeEnv<'a> {
    /// `OVERBRIDGE_IDE`.
    pub overbridge_ide: Option<&'a str>,
    /// `IDE_EDITOR`.
    pub ide_editor: Option<&'a str>,
    /// `EDITOR`, read only before the next major.
    pub editor: Option<&'a str>,
}

fn first<'a>(values: impl IntoIterator<Item = Option<&'a str>>) -> Option<&'a str> {
    values
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())
}

impl<'a> TerminalEditor<'a> {
    /// The command to run. The next major puts `VISUAL` and `EDITOR` ahead of an installed `hx`.
    #[must_use]
    pub fn command(self, next_major: bool) -> Option<&'a str> {
        let helix = self.helix.then_some("hx");
        let order = if next_major {
            [self.config, self.visual, self.editor, helix]
        } else {
            [self.config, helix, self.visual, self.editor]
        };

        first(order)
    }
}

impl<'a> IdeEnv<'a> {
    /// The IDE the environment names. The next major leaves `EDITOR` to simple edits.
    #[must_use]
    pub fn named(self, next_major: bool) -> Option<&'a str> {
        let editor = self.editor.filter(|_| !next_major);

        first([self.overbridge_ide, self.ide_editor, editor])
    }
}

/// The argv that opens `file`, at `line`, in the IDE that `command` starts, with `dir` as its project.
/// An IDE whose line syntax is unknown gets the file alone.
#[must_use]
pub fn ide_argv(command: &[String], dir: &str, file: &str, line: Option<u32>) -> Vec<String> {
    let name = command
        .first()
        .map_or("", |program| program.rsplit('/').next().unwrap_or_default());
    let at = |line: u32| format!("{file}:{line}");
    let target: Vec<String> = match (name, line) {
        ("code" | "code-insiders" | "codium" | "cursor", Some(line)) => {
            vec!["--goto".to_owned(), at(line)]
        }
        ("zed" | "zeditor", Some(line)) => vec![at(line)],
        ("webstorm" | "idea" | "pycharm" | "goland" | "clion" | "rustrover", Some(line)) => {
            vec!["--line".to_owned(), line.to_string(), file.to_owned()]
        }
        _ => vec![file.to_owned()],
    };

    command
        .iter()
        .cloned()
        .chain([dir.to_owned()])
        .chain(target)
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const ALL: TerminalEditor<'static> = TerminalEditor {
        config: Some("kak"),
        visual: Some("nvim"),
        editor: Some("nano"),
        helix: true,
    };

    #[rstest]
    #[case::config_wins(ALL, false, Some("kak"))]
    #[case::config_wins_next(ALL, true, Some("kak"))]
    #[case::helix_today(TerminalEditor { config: None, ..ALL }, false, Some("hx"))]
    #[case::visual_next(TerminalEditor { config: None, ..ALL }, true, Some("nvim"))]
    #[case::blank_is_unset(TerminalEditor { config: Some(" "), visual: Some(""), helix: false, ..ALL }, false, Some("nano"))]
    #[case::helix_last_next(TerminalEditor { helix: true, ..TerminalEditor::default() }, true, Some("hx"))]
    #[case::nothing(TerminalEditor::default(), true, None)]
    fn the_terminal_editor_follows_its_order(
        #[case] from: TerminalEditor<'static>,
        #[case] next_major: bool,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(from.command(next_major), want);
    }

    #[rstest]
    #[case::overbridge_ide(Some("zed"), Some("code"), Some("vim"), false, Some("zed"))]
    #[case::ide_editor(None, Some("code -w"), Some("vim"), false, Some("code -w"))]
    #[case::editor_today(Some(" "), None, Some("vim"), false, Some("vim"))]
    #[case::not_editor_next(None, None, Some("vim"), true, None)]
    fn the_ide_follows_its_order(
        #[case] overbridge_ide: Option<&str>,
        #[case] ide_editor: Option<&str>,
        #[case] editor: Option<&str>,
        #[case] next_major: bool,
        #[case] want: Option<&str>,
    ) {
        let from = IdeEnv {
            overbridge_ide,
            ide_editor,
            editor,
        };

        assert_eq!(from.named(next_major), want);
    }

    #[rstest]
    #[case::vscode("code", Some(7), "code /w --goto /w/a.rs:7")]
    #[case::vscode_by_path("/usr/bin/code -n", Some(7), "/usr/bin/code -n /w --goto /w/a.rs:7")]
    #[case::zed("zed", Some(7), "zed /w /w/a.rs:7")]
    #[case::webstorm("webstorm", Some(7), "webstorm /w --line 7 /w/a.rs")]
    #[case::unknown_takes_no_line("myide", Some(7), "myide /w /w/a.rs")]
    #[case::no_line("code", None, "code /w /w/a.rs")]
    fn an_ide_takes_the_line_in_its_own_syntax(
        #[case] command: &str,
        #[case] line: Option<u32>,
        #[case] want: &str,
    ) {
        let command: Vec<String> = command.split(' ').map(str::to_owned).collect();

        assert_eq!(ide_argv(&command, "/w", "/w/a.rs", line).join(" "), want);
    }
}
