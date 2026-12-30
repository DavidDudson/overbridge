//! The ground stays plain; the icon and the outline tell the state.

use gpui::prelude::FluentBuilder as _;
use gpui::{App, IntoElement, ParentElement as _, RenderOnce, Styled, Window, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, text};
use ob_gui_api::{Theme, Token};
use ob_state::Group;

use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::state_glyph::{Glyph, StateGlyph};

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
    WaitingOnChecks,
    WaitingOnCi,
    WaitingOnOthers,
    Idle,
    Done,
    Paused,
    LocalReview,
    Iceboxed,
    /// The window asked for its removal; no sidebar group has it.
    Removing,
}

impl PlateState {
    pub(crate) const ALL: [Self; 19] = [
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
        Self::WaitingOnChecks,
        Self::WaitingOnCi,
        Self::WaitingOnOthers,
        Self::Idle,
        Self::Done,
        Self::Paused,
        Self::LocalReview,
        Self::Iceboxed,
        Self::Removing,
    ];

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
            Group::WaitingOnChecks => Self::WaitingOnChecks,
            Group::WaitingOnCi => Self::WaitingOnCi,
            Group::WaitingOnOthers => Self::WaitingOnOthers,
            Group::Idle => Self::Idle,
            Group::Done => Self::Done,
            Group::Paused => Self::Paused,
            Group::LocalReview => Self::LocalReview,
            Group::Iceboxed => Self::Iceboxed,
        }
    }

    pub(crate) const fn glyph(self) -> Glyph {
        match self {
            Self::Comments => Glyph::Horn,
            Self::Input => Glyph::Wheel,
            Self::Plan => Glyph::Blueprint,
            Self::Request => Glyph::Lever,
            Self::Changes => Glyph::Wrench,
            Self::Stuck => Glyph::Anchor,
            Self::CiFailing => Glyph::Gear,
            Self::Conflict => Glyph::Spanners,
            Self::Ready => Glyph::Sail,
            Self::BurningTokens => Glyph::Torch,
            Self::WaitingOnChecks => Glyph::Gauge,
            Self::WaitingOnCi => Glyph::Propeller,
            Self::WaitingOnOthers => Glyph::Crew,
            Self::Idle => Glyph::Palm,
            Self::Done => Glyph::Crate,
            Self::Paused => Glyph::Bollards,
            Self::LocalReview => Glyph::Porthole,
            Self::Iceboxed => Glyph::Snowflake,
            Self::Removing => Glyph::Lifebuoy,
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
            Self::WaitingOnChecks
            | Self::WaitingOnCi
            | Self::WaitingOnOthers
            | Self::Idle
            | Self::Done
            | Self::Paused
            | Self::LocalReview
            | Self::Iceboxed
            | Self::Removing => Token::Edge,
        }
    }

    /// Takes the outline's colour, except where the outline is the plain edge.
    pub(crate) const fn ink(self) -> Token {
        match self {
            Self::WaitingOnChecks | Self::WaitingOnCi | Self::WaitingOnOthers => Token::InkBright,
            Self::Idle
            | Self::Done
            | Self::Paused
            | Self::LocalReview
            | Self::Iceboxed
            | Self::Removing => Token::InkMuted,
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
        matches!(self, Self::Paused | Self::Iceboxed)
    }
}

#[derive(IntoElement)]
pub(crate) struct StatePlate {
    state: PlateState,
    /// Drawn in place of the state's own glyph.
    icon: Option<Lucide>,
    ground: u32,
    outline: u32,
    ink: u32,
    number: Option<(usize, u32)>,
}

impl StatePlate {
    pub(crate) fn new(theme: &Theme, state: PlateState) -> Self {
        Self {
            state,
            icon: None,
            ground: theme.color(Token::Deck).hex(),
            outline: theme.color(state.outline()).hex(),
            ink: theme.color(state.ink()).hex(),
            number: None,
        }
    }

    /// The `Selected` ground marks the focused workspace.
    pub(crate) fn numbered(mut self, theme: &Theme, number: Option<usize>, selected: bool) -> Self {
        self.number = number.map(|number| (number, theme.color(Token::InkBright).hex()));
        if selected {
            self.ground = theme.color(Token::Selected).hex();
        }
        self
    }

    pub(crate) const fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The colour the config gives the state, on its outline and glyph.
    pub(crate) fn recolored(mut self, theme: &Theme, ink: Option<Token>) -> Self {
        if let Some(ink) = ink {
            self.ink = theme.color(ink).hex();
            self.outline = self.ink;
        }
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
            .child(self.icon.map_or_else(
                || StateGlyph::new(self.state.glyph(), rgb(self.ink)).into_any_element(),
                |icon| {
                    Icon::new(icon)
                        .with_size(px(f32::from(size::ICON)))
                        .text_color(rgb(self.ink))
                        .into_any_element()
                },
            ))
            .children(self.number.map(|(number, ink)| {
                div()
                    .typeset(text::READOUT)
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
                State::WaitingOnChecks,
                State::WaitingOnCi,
                State::WaitingOnOthers,
                State::Idle,
                State::Done,
                State::Paused,
                State::LocalReview,
                State::Iceboxed,
            ]
        );
    }

    #[test]
    fn every_sidebar_group_has_its_own_icon() {
        let icons = Group::ALL.map(|group| PlateState::of(group).glyph());
        let shared: Vec<_> = Group::ALL
            .iter()
            .zip(icons)
            .filter(|(_, icon)| icons.iter().filter(|other| *other == icon).count() > 1)
            .collect();

        assert_eq!(shared, []);
    }

    #[test]
    fn each_state_has_its_icon_outline_ink_and_dash() {
        use Glyph as Draw;
        use PlateState as State;
        // outline, ink
        const YOURS: (Token, Token) = (Token::StatusAttention, Token::StatusAttention);
        const BROKEN: (Token, Token) = (Token::StatusFailed, Token::StatusFailed);
        const READY: (Token, Token) = (Token::StageMergeable, Token::StageMergeable);
        const RUNNING: (Token, Token) = (Token::StatusRunning, Token::StatusRunning);
        const WAITING: (Token, Token) = (Token::Edge, Token::InkBright);
        const QUIET: (Token, Token) = (Token::Edge, Token::InkMuted);
        let cases = [
            (State::Comments, Draw::Horn, YOURS, false),
            (State::Input, Draw::Wheel, YOURS, false),
            (State::Plan, Draw::Blueprint, YOURS, false),
            (State::Request, Draw::Lever, YOURS, false),
            (State::Changes, Draw::Wrench, YOURS, false),
            (State::Stuck, Draw::Anchor, BROKEN, false),
            (State::CiFailing, Draw::Gear, BROKEN, false),
            (State::Conflict, Draw::Spanners, BROKEN, false),
            (State::Ready, Draw::Sail, READY, false),
            (State::BurningTokens, Draw::Torch, RUNNING, false),
            (State::WaitingOnChecks, Draw::Gauge, WAITING, false),
            (State::WaitingOnCi, Draw::Propeller, WAITING, false),
            (State::WaitingOnOthers, Draw::Crew, WAITING, false),
            (State::Idle, Draw::Palm, QUIET, false),
            (State::Done, Draw::Crate, QUIET, false),
            (State::Paused, Draw::Bollards, QUIET, true),
            (State::LocalReview, Draw::Porthole, QUIET, false),
            (State::Iceboxed, Draw::Snowflake, QUIET, true),
            (State::Removing, Draw::Lifebuoy, QUIET, false),
        ];
        let shown = PlateState::ALL.map(|state| {
            (
                state,
                state.glyph(),
                (state.outline(), state.ink()),
                state.dashed(),
            )
        });

        assert_eq!(shown, cases);
    }
}
