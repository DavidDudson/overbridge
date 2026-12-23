//! `AgentStatus`: what an agent is doing, as a glyph and a word. Each glyph has its own silhouette, so a state never
//! depends on its colour.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, px, rgb, svg,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentState {
    Running,
    NeedsYou,
    Done,
    Failed,
    Idle,
    Queued,
}

macro_rules! glyph {
    ($file:literal) => {
        (
            concat!("status/", $file, ".svg"),
            include_bytes!(concat!("../assets/status/", $file, ".svg")),
        )
    };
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

    /// The path the asset source serves the glyph under, and its drawing.
    pub(crate) const fn asset(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Running => glyph!("running"),
            Self::NeedsYou => glyph!("attention"),
            Self::Done => glyph!("done"),
            Self::Failed => glyph!("failed"),
            Self::Idle => glyph!("idle"),
            Self::Queued => glyph!("queued"),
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

    /// Leaves the word out, for a row whose label says what the glyph is about.
    pub(crate) const fn glyph_only(mut self) -> Self {
        self.word = false;
        self
    }
}

impl RenderOnce for AgentStatus {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let glyph = svg()
            .path(self.state.asset().0)
            .flex_none()
            .size(px(f32::from(size::ICON)))
            .text_color(rgb(self.colour));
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
                "status/running.svg",
                Token::StatusRunning,
                Token::InkMuted,
            ),
            (
                "Needs you",
                "status/attention.svg",
                Token::StatusAttention,
                Token::StatusAttention,
            ),
            (
                "Done",
                "status/done.svg",
                Token::StatusDone,
                Token::StatusDone,
            ),
            (
                "Failed",
                "status/failed.svg",
                Token::StatusFailed,
                Token::StatusFailed,
            ),
            ("Idle", "status/idle.svg", Token::InkMuted, Token::InkMuted),
            (
                "Queued",
                "status/queued.svg",
                Token::InkMuted,
                Token::InkMuted,
            ),
        ];
        let shown = AgentState::ALL.map(|state| {
            (
                state.word(),
                state.asset().0,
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
            .map(|state| state.asset().1)
            .collect();

        assert_eq!(drawings.len(), 6);
    }
}
