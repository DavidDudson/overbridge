//! `PaneFrame`: a pane under its header. Four corner brackets mean typing goes here, and nothing else.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
    px, rgb,
};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Theme, Token};

#[derive(IntoElement)]
pub(crate) struct PaneFrame {
    header: AnyElement,
    content: AnyElement,
    keyboard: bool,
    ground: u32,
    line: u32,
    signal: u32,
}

impl PaneFrame {
    pub(crate) fn new(theme: &Theme, header: impl IntoElement, content: impl IntoElement) -> Self {
        Self {
            header: header.into_any_element(),
            content: content.into_any_element(),
            keyboard: false,
            ground: theme.color(Token::Deck).hex(),
            line: theme.color(Token::Line).hex(),
            signal: theme.color(Token::Signal).hex(),
        }
    }

    /// Whether the pane holds the keyboard: `handle.contains_focused(window, cx)` of its focus handle.
    pub(crate) const fn keyboard(mut self, keyboard: bool) -> Self {
        self.keyboard = keyboard;
        self
    }
}

/// The corners in the order top left, top right, bottom left, bottom right.
fn brackets(signal: u32) -> [Div; 4] {
    let stroke = px(f32::from(size::BRACKET_STROKE));
    let corner = || {
        div()
            .absolute()
            .size(px(f32::from(size::BRACKET_ARM)))
            .border_color(rgb(signal))
    };
    [
        corner().top_0().left_0().border_t(stroke).border_l(stroke),
        corner().top_0().right_0().border_t(stroke).border_r(stroke),
        corner()
            .bottom_0()
            .left_0()
            .border_b(stroke)
            .border_l(stroke),
        corner()
            .bottom_0()
            .right_0()
            .border_b(stroke)
            .border_r(stroke),
    ]
}

impl RenderOnce for PaneFrame {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .h(px(f32::from(size::PANE_HEADER)))
            .px(px(f32::from(space::S12)))
            .border_b_1()
            .border_color(rgb(self.line))
            .child(self.header);
        let typing_goes_here = self.keyboard && window.is_window_active();
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(rgb(self.ground))
            .child(header)
            .child(div().flex_1().min_h_0().child(self.content))
            .when(typing_goes_here, |frame| {
                frame.children(brackets(self.signal))
            })
    }
}
