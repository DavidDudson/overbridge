//! `Hatch`: the amber slash strip that means stop, approve or deny. It means nothing else, so it takes no options.

use std::f32::consts::SQRT_2;

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, pattern_slash, px,
    rgb,
};
use ob_gui_api::metrics::size;
use ob_gui_api::{Theme, Token};

#[derive(IntoElement)]
pub(crate) struct Hatch {
    stripe: u32,
    ground: u32,
}

impl Hatch {
    pub(crate) fn new(theme: &Theme) -> Self {
        Self {
            stripe: theme.color(Token::StatusAttention).hex(),
            ground: theme.color(Token::Deck).hex(),
        }
    }
}

impl RenderOnce for Hatch {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // `pattern_slash` takes device pixels measured along the x axis, at 45 degrees to the stripes.
        let along_x = window.scale_factor() * SQRT_2;
        let pattern = pattern_slash(
            rgb(self.stripe),
            f32::from(size::HATCH_STRIPE) * along_x,
            f32::from(size::HATCH_GAP) * along_x,
        );
        div()
            .flex_none()
            .w_full()
            .h(px(f32::from(size::HATCH)))
            .bg(rgb(self.ground))
            .child(div().size_full().bg(pattern))
    }
}
