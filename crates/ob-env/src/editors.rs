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

#[cfg(test)]
mod tests {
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
}
