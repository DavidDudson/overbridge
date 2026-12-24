//! `StatePlate`: a workspace's state as a square. The ground stays plain; the icon and the outline tell the state.

use gpui::prelude::FluentBuilder as _;
use gpui::{App, IntoElement, ParentElement as _, RenderOnce, Styled, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, text};
use ob_gui_api::{Theme, Token};
use ob_state::Group;

use crate::fonts::Typeset as _;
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
    BurningTokens,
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
        Self::BurningTokens,
        Self::Waiting,
        Self::Idle,
        Self::Done,
        Self::Iceboxed,
    ];

    /// The plate of a sidebar group.
    pub(crate) const fn of(group: Group) -> Self {
        match group {
            Group::CommentProposals => Self::Comments,
            Group::WaitingForInput => Self::Input,
            Group::PlanToApprove => Self::Plan,
            Group::Requests => Self::Request,
            Group::Stuck => Self::Stuck,
            Group::ReviewReady => Self::Ready,
            Group::CiFailing => Self::CiFailing,
            Group::Conflict => Self::Conflict,
            Group::ChangesRequested => Self::Changes,
            Group::BurningTokens => Self::BurningTokens,
            Group::WaitingOnChecks | Group::WaitingOnOthers => Self::Waiting,
            Group::Idle => Self::Idle,
            Group::Done => Self::Done,
            Group::Iceboxed => Self::Iceboxed,
        }
    }

    pub(crate) const fn icon(self) -> Lucide {
        match self {
            Self::Comments => Lucide::MessageSquare,
            Self::Input => Lucide::Type,
            Self::Plan => Lucide::ListChecks,
            Self::Request => Lucide::Terminal,
            Self::Changes => Lucide::Undo2,
            Self::Stuck => Lucide::OctagonAlert,
            Self::CiFailing => Lucide::CircleX,
            Self::Conflict => Lucide::TriangleAlert,
            Self::Ready | Self::Done => Lucide::Check,
            Self::BurningTokens => Lucide::Loader,
            Self::Waiting => Lucide::Clock,
            Self::Idle => Lucide::Minus,
            Self::Iceboxed => Lucide::Asterisk,
        }
    }

    const fn outline(self) -> Token {
        match self {
            Self::Comments | Self::Input | Self::Plan | Self::Request | Self::Changes => {
                Token::StatusAttention
            }
            Self::Stuck | Self::CiFailing | Self::Conflict => Token::StatusFailed,
            Self::Ready => Token::StageMergeable,
            Self::BurningTokens => Token::StatusRunning,
            Self::Waiting | Self::Idle | Self::Done | Self::Iceboxed => Token::Edge,
        }
    }

    /// The icon takes the outline's colour, except where the outline is the plain edge.
    pub(crate) const fn ink(self) -> Token {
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
            | Self::BurningTokens => self.outline(),
        }
    }

    const fn dashed(self) -> bool {
        matches!(self, Self::Iceboxed)
    }
}

#[derive(IntoElement)]
pub(crate) struct StatePlate {
    state: PlateState,
    icon: Lucide,
    ground: u32,
    outline: u32,
    ink: u32,
    number: Option<(usize, u32)>,
}

impl StatePlate {
    pub(crate) fn new(theme: &Theme, state: PlateState) -> Self {
        Self {
            state,
            icon: state.icon(),
            ground: theme.color(Token::Deck).hex(),
            outline: theme.color(state.outline()).hex(),
            ink: theme.color(state.ink()).hex(),
            number: None,
        }
    }

    /// Writes `number` beside the icon, on the `Selected` ground when the workspace is the focused one.
    pub(crate) fn numbered(mut self, theme: &Theme, number: Option<usize>, selected: bool) -> Self {
        self.number = number.map(|number| (number, theme.color(Token::InkBright).hex()));
        if selected {
            self.ground = theme.color(Token::Selected).hex();
        }
        self
    }

    /// Draws `icon` in place of the state's own.
    pub(crate) const fn icon(mut self, icon: Lucide) -> Self {
        self.icon = icon;
        self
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
            .gap(px(1.0))
            .when(self.state.dashed(), Styled::border_dashed)
            .child(
                Icon::new(self.icon)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(rgb(self.ink)),
            )
            .children(self.number.map(|(number, ink)| {
                div()
                    .typeset(text::CAPTION)
                    .text_color(rgb(ink))
                    .child(number.to_string())
            }))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn every_sidebar_group_has_its_plate() {
        use PlateState as State;

        assert_eq!(
            Group::ALL.map(PlateState::of),
            [
                State::Comments,
                State::Input,
                State::Plan,
                State::Request,
                State::Stuck,
                State::Ready,
                State::CiFailing,
                State::Conflict,
                State::Changes,
                State::BurningTokens,
                State::Waiting,
                State::Waiting,
                State::Idle,
                State::Done,
                State::Iceboxed,
            ]
        );
    }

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
            (State::Input, Draw::Type, YOURS, false),
            (State::Plan, Draw::ListChecks, YOURS, false),
            (State::Request, Draw::Terminal, YOURS, false),
            (State::Changes, Draw::Undo2, YOURS, false),
            (State::Stuck, Draw::OctagonAlert, BROKEN, false),
            (State::CiFailing, Draw::CircleX, BROKEN, false),
            (State::Conflict, Draw::TriangleAlert, BROKEN, false),
            (State::Ready, Draw::Check, READY, false),
            (State::BurningTokens, Draw::Loader, RUNNING, false),
            (State::Waiting, Draw::Clock, WAITING, false),
            (State::Idle, Draw::Minus, QUIET, false),
            (State::Done, Draw::Check, QUIET, false),
            (State::Iceboxed, Draw::Asterisk, QUIET, true),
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
