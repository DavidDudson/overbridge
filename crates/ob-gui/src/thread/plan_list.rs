//! `PlanList`: the agent's own checklist, with the count done.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, px,
    relative,
};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::agent_status::{AgentState, AgentStatus};
use crate::controls::paint;
use crate::fonts::Typeset as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepState {
    Done,
    Current,
    NeedsYou,
    Todo,
}

impl StepState {
    /// The glyph, the label's ink and whether the row is marked as the one in hand.
    const fn look(self) -> (AgentState, Token, bool) {
        match self {
            Self::Done => (AgentState::Done, Token::InkMuted, false),
            Self::Current => (AgentState::Running, Token::InkBright, true),
            Self::NeedsYou => (AgentState::NeedsYou, Token::InkBright, true),
            Self::Todo => (AgentState::Idle, Token::Ink, false),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Step {
    /// A short imperative.
    pub(crate) label: SharedString,
    pub(crate) state: StepState,
    /// What the step waits on or produced.
    pub(crate) note: Option<SharedString>,
}

/// How far the plan is, in words.
fn count(steps: &[Step]) -> String {
    let total = steps.len();
    let done = steps
        .iter()
        .filter(|step| step.state == StepState::Done)
        .count();
    match (done, total) {
        (_, 0) => "No tasks yet".to_owned(),
        (done, total) if done == total => format!("All {total} done"),
        (done, total) => format!("{done} of {total}"),
    }
}

/// The step in hand, the one a collapsed list keeps: one waiting on the user comes before one running.
fn current(steps: &[Step]) -> Option<&Step> {
    let at = |state| steps.iter().find(|step| step.state == state);
    at(StepState::NeedsYou).or_else(|| at(StepState::Current))
}

#[derive(IntoElement)]
pub(crate) struct PlanList {
    steps: Vec<Step>,
    theme: Theme,
    collapsed: bool,
}

impl PlanList {
    pub(crate) fn new(steps: Vec<Step>, theme: &Theme) -> Self {
        Self {
            steps,
            theme: theme.clone(),
            collapsed: false,
        }
    }

    /// Keeps the count and the step in hand, for when space is short.
    pub(crate) const fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    fn row(&self, step: &Step) -> impl IntoElement + use<> {
        let colour = |token| paint(&self.theme, Some(token));
        let (glyph, ink, marked) = step.state.look();
        let note_ink = if step.state == StepState::NeedsYou {
            Token::StatusAttention
        } else {
            Token::InkMuted
        };
        div()
            .flex()
            .items_start()
            .gap(px(f32::from(space::S8)))
            .min_h(px(f32::from(size::TOOL_ROW)))
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S2)))
            .when(marked, |row| row.bg(colour(Token::Selected)))
            .child(
                div()
                    .flex_none()
                    .pt(px(f32::from(space::S2)))
                    .child(AgentStatus::new(glyph, &self.theme).glyph_only()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .typeset(text::LABEL)
                    .text_color(colour(ink))
                    .child(step.label.clone()),
            )
            .children(step.note.clone().map(|note| {
                div()
                    .min_w_0()
                    .max_w(relative(0.5))
                    .pt(px(f32::from(space::S2)))
                    .typeset(text::CAPTION)
                    .text_color(colour(note_ink))
                    .child(note)
            }))
    }
}

impl RenderOnce for PlanList {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let colour = |token| paint(&self.theme, Some(token));
        let header = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S4)))
            .child(
                div()
                    .typeset(text::LABEL_STRONG)
                    .text_color(colour(Token::InkBright))
                    .child("Tasks"),
            )
            .child(
                div()
                    .typeset(text::READOUT)
                    .text_color(colour(Token::InkMuted))
                    .child(count(&self.steps)),
            );
        let rows: Vec<_> = if self.collapsed {
            current(&self.steps)
                .map(|step| self.row(step))
                .into_iter()
                .collect()
        } else {
            self.steps.iter().map(|step| self.row(step)).collect()
        };
        let empty = self.steps.is_empty().then(|| {
            div()
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S4)))
                .typeset(text::LABEL)
                .text_color(colour(Token::InkMuted))
                .child("The agent writes its list once you approve the plan.")
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(header)
            .children(rows)
            .children(empty)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn steps(states: &[StepState]) -> Vec<Step> {
        states
            .iter()
            .enumerate()
            .map(|(index, state)| Step {
                label: format!("step {index}").into(),
                state: *state,
                note: None,
            })
            .collect()
    }

    #[test]
    fn each_step_state_has_its_glyph_ink_and_mark() {
        use StepState::{Current, Done, NeedsYou, Todo};
        let cases = [
            (Done, AgentState::Done, Token::InkMuted, false),
            (Current, AgentState::Running, Token::InkBright, true),
            (NeedsYou, AgentState::NeedsYou, Token::InkBright, true),
            (Todo, AgentState::Idle, Token::Ink, false),
        ];

        for (state, glyph, ink, marked) in cases {
            assert_eq!(state.look(), (glyph, ink, marked), "{state:?}");
        }
    }

    #[test]
    fn the_count_and_the_step_in_hand_follow_the_states() {
        use StepState::{Current, Done, NeedsYou, Todo};
        // (states, count, step in hand)
        let cases: [(&[StepState], &str, Option<&str>); 6] = [
            (&[], "No tasks yet", None),
            (&[Done, Done], "All 2 done", None),
            (&[Done, Current, Todo], "1 of 3", Some("step 1")),
            (&[Done, Done, NeedsYou], "2 of 3", Some("step 2")),
            (&[Todo, Todo], "0 of 2", None),
            (&[Current, NeedsYou], "0 of 2", Some("step 1")),
        ];

        for (states, words, kept) in cases {
            let steps = steps(states);
            assert_eq!(count(&steps), words, "{states:?}");
            assert_eq!(
                current(&steps).map(|step| step.label.as_ref()),
                kept,
                "{states:?}"
            );
        }
    }
}
