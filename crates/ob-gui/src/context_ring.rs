use std::f32::consts::TAU;

use gpui::{
    App, Bounds, IntoElement, PathBuilder, Pixels, Point, RenderOnce, Styled as _, Window, canvas,
    point, px, rgb,
};
use ob_gui_api::{Theme, Token};

const DIAMETER: f32 = 14.0;
const STROKE: f32 = 3.0;

#[derive(IntoElement)]
pub(crate) struct ContextRing {
    share: f32,
    fill: u32,
    track: u32,
}

impl ContextRing {
    pub(crate) fn share(theme: &Theme, share: f32, fill: Token) -> Self {
        Self {
            share: share.clamp(0.0, 1.0),
            fill: theme.color(fill).hex(),
            track: theme.color(Token::Line).hex(),
        }
    }

    pub(crate) fn new(theme: &Theme, pct: u64, fill: Token) -> Self {
        Self {
            share: f32::from(u8::try_from(pct.min(100)).unwrap_or(100)) / 100.0,
            fill: theme.color(fill).hex(),
            track: theme.color(Token::Line).hex(),
        }
    }
}

fn arc(bounds: Bounds<Pixels>, share: f32, colour: u32, window: &mut Window) {
    if share <= 0.0 {
        return;
    }
    let centre = bounds.center();
    let (left, top) = (f32::from(centre.x), f32::from(centre.y));
    let radius = (DIAMETER - STROKE) / 2.0;
    let at = |turn: f32| -> Point<Pixels> {
        let (sin, cos) = (turn * TAU).sin_cos();
        point(px(radius.mul_add(sin, left)), px(radius.mul_add(-cos, top)))
    };
    let radii = point(px(radius), px(radius));
    let mut path = PathBuilder::stroke(px(STROKE));
    path.move_to(at(0.0));
    path.arc_to(radii, px(0.0), false, true, at(share / 2.0));
    path.arc_to(radii, px(0.0), false, true, at(share));
    if let Ok(path) = path.build() {
        window.paint_path(path, rgb(colour));
    }
}

impl RenderOnce for ContextRing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { share, fill, track } = self;

        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                arc(bounds, 1.0, track, window);
                arc(bounds, share, fill, window);
            },
        )
        .flex_none()
        .size(px(DIAMETER))
    }
}
