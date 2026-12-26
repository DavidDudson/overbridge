//! A workspace's steps: the card's meter and the listed rows. A listed step's state is a shape as well as a colour.

use gpui::prelude::FluentBuilder as _;
use gpui::{Div, IntoElement, ParentElement as _, Styled as _, div, px, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{StepList, StepMark, StepRow, Theme, Token};

use crate::lucide::Lucide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Ring,
    Dot,
    Icon(Lucide),
}

pub(crate) const fn shape(mark: StepMark) -> Shape {
    match mark {
        StepMark::Pending => Shape::Ring,
        StepMark::Running => Shape::Dot,
        StepMark::Done => Shape::Icon(Lucide::Check),
        StepMark::Failed => Shape::Icon(Lucide::Close),
        StepMark::Skipped => Shape::Icon(Lucide::Minus),
    }
}

/// The colour of a listed step's shape.
pub(crate) const fn mark_token(mark: StepMark) -> Token {
    match mark {
        StepMark::Pending | StepMark::Skipped => Token::InkMuted,
        StepMark::Running => Token::StatusRunning,
        StepMark::Done => Token::StatusDone,
        StepMark::Failed => Token::StatusFailed,
    }
}

/// The colour of a step's segment on the meter, where a pending one is only the track.
pub(crate) const fn segment_token(mark: StepMark) -> Token {
    match mark {
        StepMark::Pending => Token::Line,
        StepMark::Running | StepMark::Done | StepMark::Failed | StepMark::Skipped => {
            mark_token(mark)
        }
    }
}

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

/// One segment a step.
pub(crate) fn meter(steps: &StepList, theme: &Theme) -> Div {
    let round = px(f32::from(size::TRACK));
    let last = steps.rows.len().saturating_sub(1);

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(size::TRACK_GAP)))
        .children(steps.rows.iter().enumerate().map(|(at, row)| {
            div()
                .w(px(f32::from(size::STEP_SEGMENT)))
                .h(px(f32::from(size::TRACK)))
                .when(at == 0, |step| step.rounded_l(round))
                .when(at == last, |step| step.rounded_r(round))
                .bg(ink(theme, segment_token(row.mark)))
        }))
}

pub(crate) fn mark(mark: StepMark, theme: &Theme) -> Div {
    let side = px(f32::from(size::STEP_MARK));
    let colour = ink(theme, mark_token(mark));
    let slot = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(side);

    match shape(mark) {
        Shape::Ring => slot.child(
            div()
                .size(side)
                .rounded_full()
                .border_1()
                .border_color(colour),
        ),
        Shape::Dot => slot.child(div().size(side).rounded_full().bg(colour)),
        Shape::Icon(icon) => slot.child(Icon::new(icon).with_size(side).text_color(colour)),
    }
}

fn row(step: &StepRow, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .child(mark(step.mark, theme))
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::STEP_NAME)))
                .child(step.label.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(ink(theme, Token::InkMuted))
                .child(
                    step.detail
                        .clone()
                        .unwrap_or_else(|| step.mark.word().to_owned()),
                ),
        )
}

/// Every step on its own line.
pub(crate) fn rows(steps: &StepList, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .children(steps.rows.iter().map(|step| row(step, theme)))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ob_gui_api::{StepMark, Token};
    use pretty_assertions::assert_eq;

    use super::{segment_token, shape};

    const MARKS: [StepMark; 5] = [
        StepMark::Pending,
        StepMark::Running,
        StepMark::Done,
        StepMark::Failed,
        StepMark::Skipped,
    ];

    #[test]
    fn every_state_has_a_shape_of_its_own() {
        let shapes: BTreeSet<String> = MARKS
            .iter()
            .map(|mark| format!("{:?}", shape(*mark)))
            .collect();

        assert_eq!(shapes.len(), MARKS.len());
    }

    #[test]
    fn a_pending_step_is_only_the_track_of_the_meter() {
        assert_eq!(segment_token(StepMark::Pending), Token::Line);
        assert_eq!(segment_token(StepMark::Failed), Token::StatusFailed);
    }
}
