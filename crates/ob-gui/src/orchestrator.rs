use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px, rgb};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use crate::fonts::Typeset as _;
use crate::pane_frame::PaneFrame;

const HEADING: &str = "Orchestrator";
const ROLE: &str = "Hands out work. It never edits code.";

pub(crate) fn screen(
    theme: &Theme,
    content: AnyElement,
    agents: AnyElement,
    agents_width: f32,
    keyboard: bool,
) -> AnyElement {
    let header = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(
            div()
                .typeset(text::TITLE)
                .text_color(rgb(theme.color(Token::InkBright).hex()))
                .child(HEADING),
        )
        .child(
            div()
                .text_color(rgb(theme.color(Token::InkMuted).hex()))
                .child(ROLE),
        );

    div()
        .size_full()
        .flex()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(PaneFrame::new(theme, header, content).keyboard(keyboard)),
        )
        .child(
            div()
                .w(px(agents_width))
                .flex_none()
                .min_h_0()
                .child(agents),
        )
        .into_any_element()
}
