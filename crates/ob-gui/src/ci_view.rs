//! A PR's CI as an icon with a job count, and as a graph of its jobs.

use std::rc::Rc;

use gpui::{
    AnyElement, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::PR_CI_JOB;
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{
    CiMark, CiState, Finish, HeaderJob, JobGroup, JobState, Theme, Token, finish, job_groups,
};

use crate::click_log::Press as _;
use crate::controls::clickable::Clickable as _;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::pr_header_view::{OnPress, Press};

const WIDTH: f32 = 720.0;
const HEIGHT: f32 = 420.0;
const NODE: f32 = 180.0;
const MINI_NODE: f32 = 130.0;
const MINI_ROWS: usize = 6;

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

/// The mark in words, for its tooltip.
pub(crate) fn words(mark: CiMark) -> String {
    let state = match mark.state {
        CiState::Running => "CI running",
        CiState::Waiting => "waiting on checks",
        CiState::Passed => "CI passed",
        CiState::Failed => "CI failed",
    };

    mark.label().map_or_else(
        || state.to_owned(),
        |count| format!("{state}, {count} jobs done"),
    )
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

/// How long the CI still takes, in words; none when no job is left.
fn left(jobs: &[HeaderJob], now: u64) -> Option<String> {
    finish(jobs, now).map(|finish| match finish {
        Finish::In(0) => "due any moment".to_owned(),
        Finish::In(ms) => format!("about {} left", elapsed(ms)),
        Finish::Unknown => "finish time unknown".to_owned(),
    })
}

fn caption(said: String, theme: &Theme) -> Div {
    div()
        .typeset(text::CAPTION)
        .text_color(paint(theme, Some(Token::InkMuted)))
        .child(said)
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

fn node(job: &HeaderJob, width: f32, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .w(px(width))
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
        )
}

/// A node that opens its job, when the graph takes the pointer and the job has a page.
fn pressable(
    id: (usize, usize, usize),
    job: &HeaderJob,
    theme: &Theme,
    on_press: &OnPress,
) -> AnyElement {
    let (group, column, row) = id;
    let frame = node(job, NODE, theme);

    if job.url.is_empty() {
        return frame.into_any_element();
    }
    let open = Rc::clone(on_press);
    let url = job.url.clone();

    frame
        .id(SharedString::from(format!("job-{group}-{column}-{row}")))
        .clickable(theme)
        .on_press(PR_CI_JOB, move |_, window, cx| {
            open(Press::Open(url.clone()), window, cx);
        })
        .into_any_element()
}

/// What a column shows when it can show only `limit`: what failed or is still to run comes first.
fn shortlist<'a>(jobs: &[&'a HeaderJob], limit: usize) -> (Vec<&'a HeaderJob>, usize) {
    let rank = |job: &HeaderJob| match job.state {
        JobState::Failed => 0,
        JobState::Running => 1,
        JobState::Queued | JobState::Waiting => 2,
        JobState::Passed | JobState::Skipped => 3,
    };
    let mut shown = jobs.to_vec();

    if shown.len() > limit {
        shown.sort_by_key(|job| rank(job));
        shown.truncate(limit);
    }

    let hidden = jobs.len().saturating_sub(shown.len());

    (shown, hidden)
}

/// Draws the jobs of the column at `(workflow, column)`.
type Column<'a> = dyn Fn((usize, usize), &[&HeaderJob]) -> Vec<AnyElement> + 'a;

/// Each workflow's title over its columns, left to right by what the jobs need.
fn workflows(jobs: &[HeaderJob], now: u64, theme: &Theme, drawn: &Column<'_>) -> Vec<Div> {
    job_groups(jobs, now)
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
                            .children(drawn((at, column), jobs)),
                    )
            });

            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S6)))
                .child(div().typeset(text::LABEL_STRONG).child(title))
                .child(div().flex().gap(px(f32::from(space::S8))).children(columns))
        })
        .collect()
}

/// Each workflow's jobs, under the words the icon stands for.
pub(crate) fn graph(
    words: Option<String>,
    jobs: &[HeaderJob],
    now: u64,
    theme: &Theme,
    on_press: &OnPress,
) -> impl IntoElement {
    let groups = workflows(jobs, now, theme, &|(at, column), jobs| {
        jobs.iter()
            .enumerate()
            .map(|(row, job)| pressable((at, column, row), job, theme, on_press))
            .collect()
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
            let said =
                left(jobs, now).map_or_else(|| words.clone(), |left| format!("{words} · {left}"));

            caption(said, theme)
        }))
        .children(groups)
}

/// How wide `mini_graph` draws the workflow with the longest chain of `needs`.
pub(crate) fn mini_width(jobs: &[HeaderJob]) -> f32 {
    let columns = job_groups(jobs, 0)
        .iter()
        .map(|group| group.columns.len())
        .max()
        .unwrap_or(0);
    let between = f32::from(space::S8).mul_add(2.0, f32::from(size::PRIORITY_ICON));

    (0..columns).fold(-between, |width, _| width + between + MINI_NODE)
}

/// The graph for a surface that takes no pointer input, so it can neither scroll nor open a job.
pub(crate) fn mini_graph(jobs: &[HeaderJob], now: u64, theme: &Theme) -> Div {
    let groups = workflows(jobs, now, theme, &|_, jobs| {
        let (shown, hidden) = shortlist(jobs, MINI_ROWS);

        shown
            .into_iter()
            .map(|job| node(job, MINI_NODE, theme).into_any_element())
            .chain((hidden > 0).then(|| {
                div()
                    .typeset(text::CAPTION)
                    .text_color(paint(theme, Some(Token::InkMuted)))
                    .child(format!("{hidden} more"))
                    .into_any_element()
            }))
            .collect()
    });

    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S8)))
        .children(left(jobs, now).map(|left| caption(left, theme)))
        .children(groups)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use ob_gui_api::{HeaderJob, JobState};

    use super::{elapsed, left, shortlist};

    #[test]
    fn elapsed_time_reads_in_minutes_once_there_is_one() {
        assert_eq!(elapsed(59_999), "59s");
        assert_eq!(elapsed(125_000), "2m05s");
    }

    #[test]
    fn the_time_left_reads_as_unknown_due_or_a_length() {
        let job = |started_at, expected_ms| HeaderJob {
            name: "test".to_owned(),
            workflow: String::new(),
            state: JobState::Running,
            url: String::new(),
            started_at: Some(started_at),
            completed_at: None,
            needs: Vec::new(),
            expected_ms,
            tail_ms: None,
        };
        let cases = [
            (job(0, None), "finish time unknown"),
            (job(0, Some(1_000)), "due any moment"),
            (job(10_000, Some(125_000)), "about 2m05s left"),
        ];

        for (job, want) in cases {
            assert_eq!(left(&[job], 10_000).as_deref(), Some(want));
        }
    }

    #[test]
    fn a_short_column_keeps_the_jobs_that_failed_or_still_run() {
        let job = |name: &str, state| HeaderJob {
            name: name.to_owned(),
            workflow: String::new(),
            state,
            url: String::new(),
            started_at: None,
            completed_at: None,
            needs: Vec::new(),
            expected_ms: None,
            tail_ms: None,
        };
        let all = [
            job("fmt", JobState::Passed),
            job("test", JobState::Running),
            job("lint", JobState::Failed),
        ];
        let (shown, hidden) = shortlist(&all.iter().collect::<Vec<_>>(), 2);
        let names: Vec<&str> = shown.iter().map(|job| job.name.as_str()).collect();

        assert_eq!((names, hidden), (vec!["lint", "test"], 1));
    }
}
