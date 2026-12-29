//! Each glyph has its own silhouette, so a state never depends on its colour.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use crate::state_glyph::{Glyph, StateGlyph};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentState {
    Running,
    NeedsYou,
    Done,
    Failed,
    Idle,
    Queued,
}

impl AgentState {
    pub(crate) const ALL: [Self; 6] = [
        Self::Running,
        Self::NeedsYou,
        Self::Done,
        Self::Failed,
        Self::Idle,
        Self::Queued,
    ];

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::NeedsYou => "Needs you",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Idle => "Idle",
            Self::Queued => "Queued",
        }
    }

    pub(crate) const fn token(self) -> Token {
        match self {
            Self::Running => Token::StatusRunning,
            Self::NeedsYou => Token::StatusAttention,
            Self::Done => Token::StatusDone,
            Self::Failed => Token::StatusFailed,
            Self::Idle | Self::Queued => Token::InkMuted,
        }
    }

    /// `StatusRunning` colours the glyph only, never text.
    const fn word_token(self) -> Token {
        match self {
            Self::Running => Token::InkMuted,
            Self::NeedsYou | Self::Done | Self::Failed | Self::Idle | Self::Queued => self.token(),
        }
    }

    pub(crate) const fn glyph(self) -> Glyph {
        match self {
            Self::Running => Glyph::Torch,
            Self::NeedsYou => Glyph::Wheel,
            Self::Done => Glyph::Crate,
            Self::Failed => Glyph::Gear,
            Self::Idle => Glyph::Palm,
            Self::Queued => Glyph::Stack,
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct AgentStatus {
    state: AgentState,
    colour: u32,
    word_colour: u32,
    word: bool,
}

impl AgentStatus {
    pub(crate) fn new(state: AgentState, theme: &Theme) -> Self {
        Self {
            state,
            colour: theme.color(state.token()).hex(),
            word_colour: theme.color(state.word_token()).hex(),
            word: true,
        }
    }

    /// For a row whose label says what the glyph is about.
    pub(crate) const fn glyph_only(mut self) -> Self {
        self.word = false;
        self
    }
}

impl RenderOnce for AgentStatus {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let glyph = StateGlyph::new(self.state.glyph(), rgb(self.colour));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S6)))
            .text_size(px(f32::from(text::LABEL.size)))
            .line_height(px(f32::from(text::LABEL.line_height)))
            .text_color(rgb(self.word_colour))
            .child(glyph)
            .children(self.word.then(|| self.state.word()))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn each_state_has_its_word_glyph_and_colour() {
        let cases = [
            (
                "Running",
                Glyph::Torch,
                Token::StatusRunning,
                Token::InkMuted,
            ),
            (
                "Needs you",
                Glyph::Wheel,
                Token::StatusAttention,
                Token::StatusAttention,
            ),
            (
                "Done",
                Glyph::Crate,
                Token::StatusDone,
                Token::StatusDone,
            ),
            (
                "Failed",
                Glyph::Gear,
                Token::StatusFailed,
                Token::StatusFailed,
            ),
            ("Idle", Glyph::Palm, Token::InkMuted, Token::InkMuted),
            (
                "Queued",
                Glyph::Stack,
                Token::InkMuted,
                Token::InkMuted,
            ),
        ];
        let shown = AgentState::ALL.map(|state| {
            (
                state.word(),
                state.glyph(),
                state.token(),
                state.word_token(),
            )
        });

        assert_eq!(shown, cases);
    }

    #[test]
    fn no_two_states_share_a_silhouette() {
        let drawings: HashSet<&[u8]> = AgentState::ALL
            .iter()
            .filter_map(|state| state.glyph().frames().first())
            .map(|(_, bytes)| *bytes)
            .collect();

        assert_eq!(drawings.len(), 6);
    }
}
