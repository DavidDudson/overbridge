//! `AgentCard`: one agent in the fleet overview. Every card has the same border whatever its status; only the
//! selected one differs.

use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
    rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};

use crate::agent_status::{AgentState, AgentStatus};
use crate::context_gauge::ContextGauge;
use crate::fleet::age;
use crate::fonts::Typeset as _;

/// The lines a summary may take. Both are always kept, so the cards of a grid line up.
const SUMMARY_LINES: u16 = 2;

/// What a card says about its agent.
pub(crate) struct Agent {
    pub(crate) state: AgentState,
    pub(crate) title: SharedString,
    /// What it is doing now, in plain words.
    pub(crate) summary: SharedString,
    pub(crate) project: SharedString,
    pub(crate) name: SharedString,
    pub(crate) context_used: u64,
    pub(crate) context_total: u64,
    /// The seconds since its last change.
    pub(crate) idle_secs: u64,
}

#[derive(IntoElement)]
pub(crate) struct AgentCard {
    agent: Agent,
    theme: Theme,
    selected: bool,
}

impl AgentCard {
    pub(crate) fn new(agent: Agent, theme: &Theme) -> Self {
        Self {
            agent,
            theme: theme.clone(),
            selected: false,
        }
    }

    pub(crate) const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

/// The share of the context window in use, in whole percent.
fn percent(used: u64, total: u64) -> u64 {
    let percent = u128::from(used)
        .saturating_mul(100)
        .checked_div(u128::from(total))
        .unwrap_or(0);
    u64::try_from(percent).unwrap_or(u64::MAX)
}

const fn surface(selected: bool) -> (Token, Token) {
    if selected {
        (Token::Selected, Token::Focus)
    } else {
        (Token::Deck, Token::Line)
    }
}

impl RenderOnce for AgentCard {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            agent,
            theme,
            selected,
        } = self;
        let colour = |token| rgb(theme.color(token).hex());
        let (ground, border) = surface(selected);
        let status = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(f32::from(space::S8)))
            .child(AgentStatus::new(agent.state, &theme))
            .child(
                div()
                    .typeset(text::CAPTION)
                    .text_color(colour(Token::InkMuted))
                    .child(age(agent.idle_secs)),
            );
        let title = div()
            .typeset(text::HEADING)
            .text_color(colour(Token::InkBright))
            .truncate()
            .child(agent.title);
        let summary = div()
            .h(px(f32::from(text::LABEL.line_height * SUMMARY_LINES)))
            .typeset(text::LABEL)
            .line_clamp(usize::from(SUMMARY_LINES))
            .child(agent.summary);
        let used = percent(agent.context_used, agent.context_total);
        let meta = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .typeset(text::READOUT)
            .text_color(colour(Token::InkMuted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{} · {}", agent.project, agent.name)),
            )
            .child(
                ContextGauge::new(
                    &theme,
                    agent.context_used,
                    agent.context_total,
                    format!("{used}%"),
                )
                .card(),
            );
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(f32::from(space::S8)))
            .p(px(f32::from(space::S12)))
            .bg(colour(ground))
            .border_1()
            .border_color(colour(border))
            .text_color(colour(Token::Ink))
            .child(status)
            .child(title)
            .child(summary)
            .child(meta)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_context_share_rounds_down_and_a_window_of_nothing_is_unused() {
        // used, total, percent
        let cases = [
            (0, 0, 0),
            (5, 0, 0),
            (1, 200, 0),
            (62_000, 200_000, 31),
            (200_000, 200_000, 100),
        ];

        for (used, total, shown) in cases {
            assert_eq!(percent(used, total), shown, "{used}/{total}");
        }
    }
}
