//! A PR's CI as an icon with a job count, and as a graph of its jobs.

use std::rc::Rc;

use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{CiMark, CiState, HeaderJob, JobGroup, JobState, Theme, Token, job_groups};

use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::pr_header_view::{OnPress, Press};

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 420.0;
const NODE: f32 = 180.0;

const fn state_icon(state: CiState) -> (Lucide, Token) {
    match state {
        CiState::Running => (Lucide::Loader, Token::StatusRunning),
        CiState::Waiting => (Lucide::Hourglass, Token::StatusAttention),
        CiState::Passed => (Lucide::Check, Token::StatusDone),
        CiState::Failed => (Lucide::CircleX, Token::StatusFailed),
    }
}

const fn job_icon(state: JobState) -> (Lucide, Token) {
    match state {
        JobState::Running => state_icon(CiState::Running),
        JobState::Queued | JobState::Waiting => state_icon(CiState::Waiting),
        JobState::Passed => state_icon(CiState::Passed),
        JobState::Failed => state_icon(CiState::Failed),
        JobState::Skipped => (Lucide::Minus, Token::InkMuted),
    }
}

fn icon((drawn, token): (Lucide, Token), theme: &Theme) -> Icon {
    Icon::new(drawn)
        .with_size(px(f32::from(size::PRIORITY_ICON)))
        .text_color(paint(theme, Some(token)))
}

pub(crate) fn mark(mark: CiMark, theme: &Theme) -> Div {
    let drawn = state_icon(mark.state);

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .child(icon(drawn, theme))
        .children(mark.label().map(|label| {
            div()
                .typeset(text::CAPTION)
                .text_color(paint(theme, Some(drawn.1)))
                .child(label)
        }))
}

fn elapsed(ms: u64) -> String {
    let seconds = ms / 1000;

    match seconds / 60 {
        0 => format!("{seconds}s"),
        minutes => format!("{minutes}m{:02}s", seconds % 60),
    }
}

fn group_title(group: &JobGroup<'_>) -> String {
    let name = if group.workflow.is_empty() {
        "Other checks"
    } else {
        group.workflow
    };
    let time = group
        .elapsed_ms
        .map_or_default(|ms| format!(" · {}", elapsed(ms)));

    format!("{name} · {}/{}{time}", group.done, group.total)
}

fn node(
    id: (usize, usize, usize),
    job: &HeaderJob,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let (group, column, row) = id;
    let frame = div()
        .id(gpui::SharedString::from(format!(
            "job-{group}-{column}-{row}"
        )))
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .w(px(NODE))
        .px(px(f32::from(space::S6)))
        .py(px(f32::from(space::S4)))
        .border_1()
        .border_color(paint(theme, Some(Token::Line)))
        .rounded(px(f32::from(radius::CONTROL)))
        .child(icon(job_icon(job.state), theme))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .typeset(text::CAPTION)
                .child(job.name.clone()),
        );

    if job.url.is_empty() {
        return frame;
    }
    let open = Rc::clone(on_press);
    let url = job.url.clone();

    frame
        .clickable(theme)
        .on_click(move |_, window, cx| open(Press::Open(url.clone()), window, cx))
}

/// Each workflow's jobs, left to right by what they need, under the words the icon stands for.
pub(crate) fn graph(
    words: Option<String>,
    jobs: &[HeaderJob],
    now: u64,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let groups = job_groups(jobs, now)
        .into_iter()
        .enumerate()
        .map(|(at, group)| {
            let title = group_title(&group);
            let columns = group.columns.iter().enumerate().map(|(column, jobs)| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(f32::from(space::S8)))
                    .children(
                        (column > 0).then(|| icon((Lucide::ChevronRight, Token::InkMuted), theme)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(f32::from(space::S4)))
                            .children(
                                jobs.iter().enumerate().map(|(row, job)| {
                                    node((at, column, row), job, theme, on_press)
                                }),
                            ),
                    )
            });

            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S6)))
                .child(div().typeset(text::LABEL_STRONG).child(title))
                .child(div().flex().gap(px(f32::from(space::S8))).children(columns))
        });

    div()
        .id("pr-job-graph")
        .max_w(px(WIDTH))
        .max_h(px(HEIGHT))
        .overflow_scroll()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S12)))
        .p(px(f32::from(space::S12)))
        .children(words.map(|words| {
            div()
                .typeset(text::CAPTION)
                .text_color(paint(theme, Some(Token::InkMuted)))
                .child(words)
        }))
        .children(groups)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::elapsed;

    #[test]
    fn elapsed_time_reads_in_minutes_once_there_is_one() {
        assert_eq!(elapsed(59_999), "59s");
        assert_eq!(elapsed(125_000), "2m05s");
    }
}
