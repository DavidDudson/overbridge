//! `KeyHint`: the shortcut of an action, as the keymap names it, so a rebound key shows correctly.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div,
};
use gpui_component::kbd::Kbd;
use ob_gui_api::metrics::text;
use ob_gui_api::{Action, Theme, Token};

use crate::controls::paint;
use crate::fonts::Typeset as _;

/// The word on the hint for a key the table spells otherwise.
fn word(key: &str) -> &str {
    match key {
        " " => "space",
        "escape" => "esc",
        other => other,
    }
}

#[derive(IntoElement)]
pub(crate) struct KeyHint {
    key: SharedString,
    theme: Theme,
}

impl KeyHint {
    /// `key` as the keymap writes it, such as `shift-x`.
    pub(crate) fn new(key: &str, theme: &Theme) -> Self {
        Self {
            key: SharedString::from(word(key).to_owned()),
            theme: theme.clone(),
        }
    }

    pub(crate) fn action(action: Action, theme: &Theme) -> Self {
        Self::new(action.key(), theme)
    }
}

impl RenderOnce for KeyHint {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex_none()
            .typeset(text::READOUT)
            .text_color(paint(&self.theme, Some(Token::InkMuted)))
            .child(Kbd::label(self.key).appearance(false))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_hint_keeps_the_keymaps_name_but_for_space_and_escape() {
        let cases = [
            (" ", "space"),
            ("escape", "esc"),
            ("shift-x", "shift-x"),
            ("ctrl-c", "ctrl-c"),
            ("G", "G"),
        ];

        for (key, shown) in cases {
            assert_eq!(word(key), shown, "{key:?}");
        }
    }
}
