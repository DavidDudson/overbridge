//! The shortcuts sheet: every key the window takes, over the whole window. Its rows come from the tables that bind them.

use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Styled as _, Window, div, px,
};
use ob_gui_api::metrics::{radius, space, text};
use ob_gui_api::{Theme, Token, WORKSPACE_LIST, action_commands};

use crate::chords::CHORDS;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::overlays::key_hint::KeyHint;
use crate::overlays::surface;
use crate::screens::{SCREENS, key_label};

type OnClose = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One column: its heading, and each key with what it does.
type Column = (&'static str, Vec<(String, String)>);

fn columns() -> [Column; 3] {
    let screens = SCREENS
        .iter()
        .map(|row| (key_label(row.key), row.label.to_owned()));
    let palette = ("Ctrl-K".to_owned(), "Command palette".to_owned());
    let chords = CHORDS
        .iter()
        .map(|chord| (key_label(chord.key), chord.does.to_owned()));
    let list = WORKSPACE_LIST
        .into_iter()
        .zip(action_commands(&WORKSPACE_LIST))
        .map(|(action, command)| {
            let suffix = format!(" ({})", action.key());
            let does = command
                .title
                .strip_suffix(&suffix)
                .unwrap_or(&command.title);
            (action.key().to_owned(), does.to_owned())
        });

    [
        ("Screens", screens.chain([palette]).collect()),
        ("Panes and tabs", chords.collect()),
        ("Workspace list", list.collect()),
    ]
}

#[derive(IntoElement)]
pub(crate) struct Shortcuts {
    theme: Theme,
    on_close: Option<OnClose>,
}

impl Shortcuts {
    pub(crate) fn new(theme: &Theme) -> Self {
        Self {
            theme: theme.clone(),
            on_close: None,
        }
    }

    /// Runs on a click outside the sheet.
    pub(crate) fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Box::new(handler));
        self
    }

    /// The sheet itself, without the layer under it.
    pub(crate) fn card(theme: &Theme) -> gpui::Div {
        let ink = |token| paint(theme, Some(token));
        let columns = columns().map(|(heading, rows)| {
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S4)))
                .child(
                    div()
                        .typeset(text::LABEL_STRONG)
                        .text_color(ink(Token::InkBright))
                        .child(heading),
                )
                .children(rows.into_iter().map(|(key, does)| {
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(f32::from(space::S16)))
                        .child(div().text_color(ink(Token::Ink)).child(does))
                        .child(KeyHint::new(&key, theme))
                }))
        });

        surface(div(), theme, radius::POPUP)
            .flex()
            .gap(px(f32::from(space::S24)))
            .p(px(f32::from(space::S16)))
            .typeset(text::LABEL)
            .children(columns)
    }
}

impl RenderOnce for Shortcuts {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        use gpui::StatefulInteractiveElement as _;

        let close = self.on_close;
        let layer = div()
            .id("shortcuts")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(
                Self::card(&self.theme)
                    .id("shortcuts-card")
                    .on_click(|_, _, cx| cx.stop_propagation()),
            );
        match close {
            Some(close) => layer.on_click(close),
            None => layer,
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_sheet_names_list_keys_without_repeating_them() {
        let [_, _, (_, list)] = columns();

        assert_eq!(
            list.first(),
            Some(&("j".to_owned(), "Move down".to_owned()))
        );
    }
}
