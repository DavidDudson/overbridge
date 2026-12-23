//! `Message`: one turn of prose in a transcript. Yours sits between rules, the agent's straight on the ground.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString, StyleRefinement,
    Styled as _, Window, div, px,
};
use gpui_component::text::TextView;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::paint;
use crate::fonts::{self, Typeset as _};

/// Who wrote the turn.
#[derive(Debug, Clone)]
pub(crate) enum Author {
    You,
    /// An agent, by its product name.
    Agent(SharedString),
}

/// A link a browser takes, rather than a file or another program.
fn web(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

#[derive(IntoElement)]
pub(crate) struct Message {
    id: ElementId,
    author: Author,
    time: SharedString,
    markdown: SharedString,
    theme: Theme,
}

impl Message {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        author: Author,
        time: impl Into<SharedString>,
        markdown: impl Into<SharedString>,
        theme: &Theme,
    ) -> Self {
        Self {
            id: id.into(),
            author,
            time: time.into(),
            markdown: markdown.into(),
            theme: theme.clone(),
        }
    }
}

impl RenderOnce for Message {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = |token| paint(&self.theme, Some(token));
        let (name, yours) = match self.author {
            Author::You => (SharedString::from("You"), true),
            Author::Agent(name) => (name, false),
        };
        let code = StyleRefinement::default()
            .font_family(fonts::MONO)
            .bg(colour(Token::Deck))
            .border_1()
            .border_color(colour(Token::Line))
            .rounded(px(f32::from(radius::CONTROL)));
        let header = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(
                div()
                    .typeset(text::LABEL_STRONG)
                    .text_color(colour(Token::InkBright))
                    .child(name),
            )
            .child(
                div()
                    .typeset(text::CAPTION)
                    .text_color(colour(Token::InkMuted))
                    .child(self.time),
            );
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(f32::from(size::READING)))
            .gap(px(f32::from(space::S2)))
            .px(px(f32::from(space::S12)))
            .when(yours, |turn| {
                turn.py(px(f32::from(space::S8)))
                    .border_t_1()
                    .border_b_1()
                    .border_color(colour(Token::Line))
            })
            .child(header)
            .child(
                div()
                    .typeset(text::READING)
                    .text_color(colour(Token::InkBright))
                    .child(
                        TextView::markdown(self.id, self.markdown)
                            .selectable(true)
                            .inline_code_style(code)
                            // An agent's text names the link, so only the web may be opened from it.
                            .on_link_click(|url, _, _, cx| {
                                if web(url) {
                                    cx.open_url(url);
                                }
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn only_web_links_open() {
        let cases = [
            ("https://example.com/a", true),
            ("HTTP://example.com", true),
            ("file:///etc/passwd", false),
            ("vscode://open?x=1", false),
            ("javascript:alert(1)", false),
            ("docs/a.md", false),
        ];

        for (url, opens) in cases {
            assert_eq!(web(url), opens, "{url}");
        }
    }
}
