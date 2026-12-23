//! `StatePlate`: a workspace's state as a square. The ground stays plain; the icon and the outline tell the state.

use gpui::prelude::FluentBuilder as _;
use gpui::{App, IntoElement, ParentElement as _, RenderOnce, Styled, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::size;
use ob_gui_api::{Theme, Token};

use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateState {
    Comments,
    Input,
    Plan,
    Request,
    Changes,
    Stuck,
    CiFailing,
    Conflict,
    Ready,
    Working,
    Waiting,
    Idle,
    Done,
    Iceboxed,
}

impl PlateState {
    pub(crate) const ALL: [Self; 14] = [
        Self::Comments,
        Self::Input,
        Self::Plan,
        Self::Request,
        Self::Changes,
        Self::Stuck,
        Self::CiFailing,
        Self::Conflict,
        Self::Ready,
        Self::Working,
        Self::Waiting,
        Self::Idle,
        Self::Done,
        Self::Iceboxed,
    ];

    const fn icon(self) -> Lucide {
        match self {
            Self::Comments => Lucide::MessageSquare,
            Self::Input => Lucide::CircleQuestionMark,
            Self::Plan => Lucide::ListChecks,
            Self::Request => Lucide::Terminal,
            Self::Changes => Lucide::Pencil,
            Self::Stuck => Lucide::OctagonAlert,
            Self::CiFailing => Lucide::CircleX,
            Self::Conflict => Lucide::TriangleAlert,
            Self::Ready | Self::Done => Lucide::Check,
            Self::Working => Lucide::Loader,
            Self::Waiting => Lucide::Clock,
            Self::Idle => Lucide::Minus,
            Self::Iceboxed => Lucide::Snowflake,
        }
    }

    const fn outline(self) -> Token {
        match self {
            Self::Comments | Self::Input | Self::Plan | Self::Request | Self::Changes => {
                Token::StatusAttention
            }
            Self::Stuck | Self::CiFailing | Self::Conflict => Token::StatusFailed,
            Self::Ready => Token::StageMergeable,
            Self::Working => Token::StatusRunning,
            Self::Waiting | Self::Idle | Self::Done | Self::Iceboxed => Token::Edge,
        }
    }

    /// The icon takes the outline's colour, except where the outline is the plain edge.
    const fn ink(self) -> Token {
        match self {
            Self::Waiting => Token::InkBright,
            Self::Idle | Self::Done | Self::Iceboxed => Token::InkMuted,
            Self::Comments
            | Self::Input
            | Self::Plan
            | Self::Request
            | Self::Changes
            | Self::Stuck
            | Self::CiFailing
            | Self::Conflict
            | Self::Ready
            | Self::Working => self.outline(),
        }
    }

    const fn dashed(self) -> bool {
        matches!(self, Self::Iceboxed)
    }
}

#[derive(IntoElement)]
pub(crate) struct StatePlate {
    state: PlateState,
    ground: u32,
    outline: u32,
    ink: u32,
}

impl StatePlate {
    pub(crate) fn new(theme: &Theme, state: PlateState) -> Self {
        Self {
            state,
            ground: theme.color(Token::Deck).hex(),
            outline: theme.color(state.outline()).hex(),
            ink: theme.color(state.ink()).hex(),
        }
    }
}

impl RenderOnce for StatePlate {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(f32::from(size::STATE_PLATE)))
            .bg(rgb(self.ground))
            .border_1()
            .border_color(rgb(self.outline))
            .when(self.state.dashed(), Styled::border_dashed)
            .child(
                Icon::new(self.state.icon())
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(rgb(self.ink)),
            )
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn each_state_has_its_icon_outline_ink_and_dash() {
        use Lucide as Draw;
        use PlateState as State;
        // outline, ink
        const YOURS: (Token, Token) = (Token::StatusAttention, Token::StatusAttention);
        const BROKEN: (Token, Token) = (Token::StatusFailed, Token::StatusFailed);
        const READY: (Token, Token) = (Token::StageMergeable, Token::StageMergeable);
        const RUNNING: (Token, Token) = (Token::StatusRunning, Token::StatusRunning);
        const WAITING: (Token, Token) = (Token::Edge, Token::InkBright);
        const QUIET: (Token, Token) = (Token::Edge, Token::InkMuted);
        let cases = [
            (State::Comments, Draw::MessageSquare, YOURS, false),
            (State::Input, Draw::CircleQuestionMark, YOURS, false),
            (State::Plan, Draw::ListChecks, YOURS, false),
            (State::Request, Draw::Terminal, YOURS, false),
            (State::Changes, Draw::Pencil, YOURS, false),
            (State::Stuck, Draw::OctagonAlert, BROKEN, false),
            (State::CiFailing, Draw::CircleX, BROKEN, false),
            (State::Conflict, Draw::TriangleAlert, BROKEN, false),
            (State::Ready, Draw::Check, READY, false),
            (State::Working, Draw::Loader, RUNNING, false),
            (State::Waiting, Draw::Clock, WAITING, false),
            (State::Idle, Draw::Minus, QUIET, false),
            (State::Done, Draw::Check, QUIET, false),
            (State::Iceboxed, Draw::Snowflake, QUIET, true),
        ];
        let shown = PlateState::ALL.map(|state| {
            (
                state,
                state.icon(),
                (state.outline(), state.ink()),
                state.dashed(),
            )
        });

        assert_eq!(shown, cases);
    }
}
