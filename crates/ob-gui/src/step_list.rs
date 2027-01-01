//! A workspace's steps: the card's meter and the listed rows. A listed step's state is a shape as well as a colour.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px, rgb,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{CiMark, StepCheck, StepList, StepMark, StepResult, StepRow, Theme, Token};
use ob_gui_views::CheckIcon;

use crate::check_icon::hovered;
use crate::ci_view;
use crate::lucide::Lucide;
use crate::overlays::tooltip::Tooltip;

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

/// How many icons a row holds.
const SHOWN_CHECKS: usize = 6;

/// One check for each icon and result, the first of them, in the order given.
fn shown_checks(checks: &[StepCheck]) -> Vec<&StepCheck> {
    let mut seen = Vec::new();

    checks
        .iter()
        .filter(|check| {
            let face = (icon_of(check), check.result);
            let new = !seen.contains(&face);
            seen.push(face);
            new
        })
        .take(SHOWN_CHECKS)
        .collect()
}

/// A refused command ran nothing, so it has the Refused drawing and no kind or scope.
fn icon_of(check: &StepCheck) -> CheckIcon {
    match check.result {
        StepResult::Refused => CheckIcon::REFUSED,
        StepResult::Passed | StepResult::Failed => {
            CheckIcon::of(&check.command, crate::providers::PROVIDERS.vocabulary())
        }
    }
}

pub(crate) const fn check_token(result: StepResult) -> Token {
    match result {
        StepResult::Passed => Token::StatusDone,
        StepResult::Failed => Token::StatusFailed,
        StepResult::Refused => Token::InkMuted,
    }
}

fn checks(step: &StepRow, theme: &Theme) -> Option<Div> {
    let shown = shown_checks(&step.checks);

    (!shown.is_empty()).then(|| {
        div()
            .flex()
            .flex_none()
            .gap(px(f32::from(space::S2)))
            .children(shown.into_iter().enumerate().map(|(at, check)| {
                div().id(("step-check", at)).child(hovered(
                    icon_of(check),
                    size::CHECK_ICON_SMALLEST,
                    check_token(check.result),
                    theme,
                ))
            }))
    })
}

fn ci_mark(step: &StepRow, ci: Option<CiMark>, theme: &Theme) -> Option<Tooltip> {
    ci.filter(|_| step.ci).map(|mark| {
        Tooltip::new(
            "step-ci",
            ci_view::words(mark),
            ci_view::mark(mark, theme),
            theme,
        )
    })
}

fn row(step: &StepRow, ci: Option<CiMark>, theme: &Theme) -> impl IntoElement {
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
        .children(checks(step, theme))
        .children(ci_mark(step, ci, theme))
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

/// Every step on its own line; `ci` is drawn on the CI step.
pub(crate) fn rows(steps: &StepList, ci: Option<CiMark>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .children(steps.rows.iter().map(|step| row(step, ci, theme)))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ob_gui_api::StepResult::{Failed, Passed, Refused};
    use ob_gui_api::{StepCheck, StepMark, Token};
    use pretty_assertions::assert_eq;

    use super::{segment_token, shape, shown_checks};

    #[test]
    fn a_row_draws_one_icon_for_each_kind_scope_and_result() {
        let check = |command: &str, result| StepCheck {
            command: command.to_owned(),
            result,
        };
        let checks = [
            check("cargo test -p a", Failed),
            check("cargo test -p a", Passed),
            check("cargo test -p b", Passed),
            check("cargo clippy -p a", Passed),
            check("cargo test --workspace", Refused),
            check("nx run-many -t lint", Refused),
        ];

        let shown: Vec<_> = shown_checks(&checks)
            .iter()
            .map(|check| (check.command.as_str(), check.result))
            .collect();

        assert_eq!(
            shown,
            [
                ("cargo test -p a", Failed),
                ("cargo test -p a", Passed),
                ("cargo clippy -p a", Passed),
                ("cargo test --workspace", Refused),
            ]
        );
    }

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
