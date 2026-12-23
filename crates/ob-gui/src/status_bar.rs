//! `StatusBar`: the window's bottom line. The server, `main` in each repo, running apps and the usage limits.

use std::f32::consts::TAU;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Bounds, Div, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, px,
};
use gpui_component::plot::shape::{Arc, ArcData};
use gpui_component::status_bar::StatusBar as Bar;
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

type OnOpen = Rc<dyn Fn(StatusTarget, &mut Window, &mut App)>;

/// How CI stands on a repo's `main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MainState {
    Passing,
    Failing,
    Running,
}

/// The shape of a `main` mark, so no state is told by colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Dot,
    Square,
    Ring,
}

const fn mark(state: MainState) -> (Mark, Token) {
    match state {
        MainState::Passing => (Mark::Dot, Token::StatusDone),
        MainState::Failing => (Mark::Square, Token::StatusFailed),
        MainState::Running => (Mark::Ring, Token::StatusAttention),
    }
}

/// How much of one usage limit is spent.
pub(crate) struct Limit {
    pub(crate) name: SharedString,
    pub(crate) percent: u8,
}

pub(crate) struct StatusFacts {
    pub(crate) connected: bool,
    pub(crate) mains: Vec<(SharedString, MainState)>,
    pub(crate) apps: u32,
    pub(crate) limits: Vec<Limit>,
}

/// What was clicked. A repo or a limit is its place in [`StatusFacts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatusTarget {
    Server,
    Main(usize),
    Apps,
    Limit(usize),
}

#[derive(IntoElement)]
pub(crate) struct StatusBar {
    facts: StatusFacts,
    theme: Theme,
    on_open: Option<OnOpen>,
}

impl StatusBar {
    pub(crate) fn new(facts: StatusFacts, theme: &Theme) -> Self {
        Self {
            facts,
            theme: theme.clone(),
            on_open: None,
        }
    }

    pub(crate) fn on_open(
        mut self,
        handler: impl Fn(StatusTarget, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

/// What every item of a bar shares.
struct Draw {
    theme: Theme,
    on_open: Option<OnOpen>,
}

impl Draw {
    fn item(&self, id: impl Into<SharedString>, target: StatusTarget) -> Stateful<Div> {
        let hover = paint(&self.theme, Some(Token::Hull));
        row(space::S4)
            .id(id.into())
            .when_some(self.on_open.clone(), |item, open| {
                item.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(move |_, window, cx| open(target, window, cx))
            })
    }

    fn colour(&self, token: Token) -> gpui::Hsla {
        paint(&self.theme, Some(token))
    }

    fn mark(&self, state: MainState) -> Div {
        let (shape, token) = mark(state);
        let colour = self.colour(token);
        let base = div().flex_none().size(px(f32::from(size::STATUS_MARK)));
        match shape {
            Mark::Dot => base.rounded_full().bg(colour),
            Mark::Square => base.bg(colour),
            Mark::Ring => base.rounded_full().border_2().border_color(colour),
        }
    }

    fn ring(&self, percent: u8) -> impl IntoElement + use<> {
        let spent = self.colour(Token::Ink);
        let left = self.colour(Token::Line);
        let end = f32::from(percent.min(100)) / 100.0 * TAU;
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let radius = f32::from(size::USAGE_RING) / 2.0;
                let ring = Arc::new().inner_radius(radius / 2.0).outer_radius(radius);
                ring.paint(&ArcData::new(&(), 0, 1.0, 0.0, TAU), left, &bounds, window);
                if end > 0.0 {
                    ring.paint(&ArcData::new(&(), 1, 1.0, 0.0, end), spent, &bounds, window);
                }
            },
        )
        .flex_none()
        .size(px(f32::from(size::USAGE_RING)))
    }
}

fn row(gap: u16) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(gap)))
}

impl RenderOnce for StatusBar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let draw = Draw {
            theme: self.theme,
            on_open: self.on_open,
        };
        let facts = self.facts;
        let server = draw.item("status-server", StatusTarget::Server);
        let server = if facts.connected {
            server.child("Connected")
        } else {
            server
                .text_color(draw.colour(Token::StatusFailed))
                .child(Icon::new(Lucide::Close).with_size(px(f32::from(size::ICON))))
                .child("Server disconnected")
        };
        let mains = (!facts.mains.is_empty()).then(|| {
            row(space::S8)
                .child("main")
                .children(
                    facts
                        .mains
                        .into_iter()
                        .enumerate()
                        .map(|(index, (name, state))| {
                            let id = SharedString::from(format!("status-main-{name}"));
                            draw.item(id, StatusTarget::Main(index))
                                .child(draw.mark(state))
                                .child(name)
                        }),
                )
        });
        let apps = match facts.apps {
            0 => "No apps running".to_owned(),
            1 => "1 app running".to_owned(),
            count => format!("{count} apps running"),
        };
        let limits = facts.limits.into_iter().enumerate().map(|(index, limit)| {
            let id = SharedString::from(format!("status-limit-{}", limit.name));
            draw.item(id, StatusTarget::Limit(index))
                .child(draw.ring(limit.percent))
                .child(limit.name)
        });
        Bar::new()
            .h(px(f32::from(size::STATUS_BAR)))
            .flex_none()
            .w_full()
            .py_0()
            .px(px(f32::from(space::S12)))
            .typeset(text::CAPTION)
            .text_color(draw.colour(Token::InkMuted))
            // One row of our own: the library's two ends would clip the limits as fast as a long list of repos.
            .child(
                row(space::S16)
                    .flex_1()
                    .min_w_0()
                    .child(
                        row(space::S16)
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(server)
                            .children(mains)
                            .child(draw.item("status-apps", StatusTarget::Apps).child(apps)),
                    )
                    .child(row(space::S16).children(limits)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_main_state_has_its_own_shape_and_colour() {
        let cases = [
            (MainState::Passing, (Mark::Dot, Token::StatusDone)),
            (MainState::Failing, (Mark::Square, Token::StatusFailed)),
            (MainState::Running, (Mark::Ring, Token::StatusAttention)),
        ];
        for (state, expected) in cases {
            assert_eq!(mark(state), expected, "{state:?}");
        }
    }
}
