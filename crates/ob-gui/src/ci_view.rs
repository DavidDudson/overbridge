//! CI as an icon with a job count, as a graph of jobs, as the popover's failures and as the docked panel.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::control_ids::{PR_CI_FOLD, PR_CI_HIDE, PR_CI_JOB, PR_CI_PANEL};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{
    CiMark, CiState, Finish, Folds, Header, HeaderJob, JobGroup, JobState, Theme, Token, finish,
    job_groups, passed_words,
};

use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;

const FAILURES_WIDTH: f32 = 320.0;
const FAILURES_HEIGHT: f32 = 320.0;
const NODE: f32 = 180.0;
const MINI_NODE: f32 = 130.0;
const MINI_ROWS: usize = 6;

pub(crate) type OnOpen = Rc<dyn Fn(String, &mut Window, &mut App)>;
/// Takes the scope, the workflow and whether it is now open.
pub(crate) type OnFold = Rc<dyn Fn(String, String, bool, &mut Window, &mut App)>;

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

/// `words`, then how long the CI still takes.
pub(crate) fn with_left(words: String, jobs: &[HeaderJob], now: u64) -> String {
    match left(jobs, now) {
        Some(left) => format!("{words} \u{b7} {left}"),
        None => words,
    }
}

fn group_title(group: &JobGroup<'_>, cut: bool) -> String {
    let name = if group.workflow.is_empty() {
        "Other checks"
    } else {
        group.workflow
    };
    let time = group
        .elapsed_ms
        .map_or_default(|ms| format!(" · {}", elapsed(ms)));

    let more = if cut { "+" } else { "" };

    format!("{name} · {}/{}{more}{time}", group.done, group.total)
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

/// A node that opens its job, when the job has a page.
fn pressable(
    id: String,
    job: &HeaderJob,
    width: f32,
    theme: &Theme,
    on_open: &OnOpen,
) -> AnyElement {
    let frame = node(job, width, theme);

    if job.url.is_empty() {
        return frame.into_any_element();
    }
    let open = Rc::clone(on_open);
    let url = job.url.clone();

    frame
        .id(SharedString::from(id))
        .clickable(theme)
        .on_press(PR_CI_JOB, move |_, window, cx| {
            open(url.clone(), window, cx);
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

/// Draws the jobs of the column at this index.
type Column<'a> = dyn Fn(usize, &[&HeaderJob]) -> Vec<AnyElement> + 'a;

/// A workflow's columns, left to right by what the jobs need.
fn columns(group: &JobGroup<'_>, theme: &Theme, drawn: &Column<'_>) -> Div {
    let columns = group.columns.iter().enumerate().map(|(column, jobs)| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .children((column > 0).then(|| icon((Lucide::ChevronRight, Token::InkMuted), theme)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(f32::from(space::S4)))
                    .children(drawn(column, jobs)),
            )
    });

    div().flex().gap(px(f32::from(space::S8))).children(columns)
}

/// Whose jobs a tree draws, and what its presses do.
pub(crate) struct Tree<'a> {
    /// What the jobs belong to, which keeps its folds and element ids apart from another's.
    pub(crate) scope: &'a str,
    pub(crate) jobs: &'a [HeaderJob],
    /// The check list was cut short, so no workflow reads as complete.
    pub(crate) cut: bool,
    pub(crate) folds: &'a Folds,
    pub(crate) on_fold: &'a OnFold,
    pub(crate) on_open: &'a OnOpen,
}

/// A column's jobs, each with an id under `prefix`.
fn nodes(prefix: &str, jobs: &[&HeaderJob], theme: &Theme, on_open: &OnOpen) -> Vec<AnyElement> {
    jobs.iter()
        .enumerate()
        .map(|(row, job)| pressable(format!("{prefix}-{row}"), job, NODE, theme, on_open))
        .collect()
}

/// Each workflow under a title that folds it.
pub(crate) fn tree(tree: &Tree<'_>, now: u64, theme: &Theme) -> Div {
    let scope = tree.scope;
    let groups = job_groups(tree.jobs, now)
        .into_iter()
        .enumerate()
        .map(|(at, group)| {
            let open = tree.folds.is_open(scope, &group, tree.cut);
            let fold = Rc::clone(tree.on_fold);
            let (owner, workflow) = (scope.to_owned(), group.workflow.to_owned());
            let chevron = if open {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            };
            let title = div()
                .id(SharedString::from(format!("ci-fold-{scope}-{at}")))
                .debug_selector({
                    let selector = format!("ci-fold-{scope}-{at}");
                    move || selector
                })
                .flex()
                .items_center()
                .gap(px(f32::from(space::S6)))
                .typeset(text::LABEL_STRONG)
                .clickable(theme)
                .on_press(PR_CI_FOLD, move |_, window, cx| {
                    fold(owner.clone(), workflow.clone(), !open, window, cx);
                })
                .child(icon((chevron, Token::InkMuted), theme))
                .child(group_title(&group, tree.cut));
            let jobs = open.then(|| {
                columns(&group, theme, &|column, jobs| {
                    nodes(
                        &format!("job-{scope}-{at}-{column}"),
                        jobs,
                        theme,
                        tree.on_open,
                    )
                })
                .id(SharedString::from(format!("ci-columns-{scope}-{at}")))
                .overflow_x_scroll()
            });

            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S6)))
                .child(title)
                .children(jobs)
        });

    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(f32::from(space::S12)))
        .children(groups)
}

/// The popover under the header's CI mark: how many passed, what failed and the way to the panel.
pub(crate) fn failures(
    jobs: &[HeaderJob],
    now: u64,
    theme: &Theme,
    on_open: &OnOpen,
    on_panel: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let failed = jobs
        .iter()
        .filter(|job| job.state == JobState::Failed)
        .enumerate()
        .map(|(row, job)| {
            let id = format!("ci-failed-{row}");

            pressable(id, job, FAILURES_WIDTH, theme, on_open)
        });

    div()
        .id("pr-ci-failures")
        .debug_selector(|| "pr-ci-failures".to_owned())
        .max_h(px(FAILURES_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S6)))
        .p(px(f32::from(space::S12)))
        .child(div().typeset(text::LABEL_STRONG).child(with_left(
            passed_words(jobs, false),
            jobs,
            now,
        )))
        .children(failed)
        .child(
            Button::new("pr-ci-open-panel", "Open CI panel", theme)
                .on_press(PR_CI_PANEL, move |_, window, cx| on_panel(window, cx)),
        )
}

/// What the docked panel draws.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Body<'a> {
    Said(&'static str),
    /// Each PR with checks: its scope, its title and its jobs.
    Listed(Vec<(String, String, &'a [HeaderJob])>),
}

/// The workspace's PRs with checks; none while the header is not read.
pub(crate) fn body(header: Option<&Header>) -> Body<'_> {
    let Some(header) = header else {
        return Body::Said("Reading checks\u{2026}");
    };
    let prs = header
        .repos
        .iter()
        .flat_map(|repo| repo.prs.iter().map(move |pr| (repo, pr)));
    if prs.clone().next().is_none() {
        return Body::Said("No pull request here");
    }
    let counted = prs
        .clone()
        .filter_map(|(_, pr)| pr.checks.as_ref())
        .any(|checks| checks.passed > 0 || checks.pending > 0 || !checks.failing.is_empty());
    let listed: Vec<_> = prs
        .filter_map(|(repo, pr)| {
            let jobs = pr.checks.as_ref().map(|checks| checks.jobs.as_slice())?;
            if jobs.is_empty() {
                return None;
            }
            let scope = format!("{}#{}", repo.repo, pr.number);
            let title = format!(
                "{} #{} \u{b7} {}",
                repo.repo,
                pr.number,
                passed_words(jobs, false)
            );

            Some((scope, title, jobs))
        })
        .collect();

    match (listed.is_empty(), counted) {
        (false, _) => Body::Listed(listed),
        (true, true) => Body::Said("Job details unavailable"),
        (true, false) => Body::Said("No checks ran"),
    }
}

/// The docked CI panel.
pub(crate) fn panel(
    body: &Body<'_>,
    (folds, on_fold, on_open): (&Folds, &OnFold, &OnOpen),
    now: u64,
    theme: &Theme,
    on_hide: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .border_b_1()
        .border_color(paint(theme, Some(Token::Line)))
        .child(
            div()
                .flex_1()
                .text_color(paint(theme, Some(Token::InkBright)))
                .child("CI"),
        )
        .child(
            div().debug_selector(|| "ci-panel-hide".to_owned()).child(
                IconButton::new("ci-panel-hide", Lucide::Close, "Hide", theme)
                    .on_press(PR_CI_HIDE, move |_, window, cx| on_hide(window, cx)),
            ),
        );
    let content: Vec<Div> = match body {
        Body::Said(words) => vec![
            div()
                .text_color(paint(theme, Some(Token::InkMuted)))
                .child(*words),
        ],
        Body::Listed(prs) => prs
            .iter()
            .map(|(scope, title, jobs)| {
                let drawn = Tree {
                    scope,
                    jobs,
                    cut: false,
                    folds,
                    on_fold,
                    on_open,
                };

                div()
                    .flex()
                    .flex_col()
                    .gap(px(f32::from(space::S8)))
                    .child(
                        div()
                            .text_color(paint(theme, Some(Token::InkBright)))
                            .child(with_left(title.clone(), jobs, now)),
                    )
                    .child(tree(&drawn, now, theme))
            })
            .collect(),
    };

    div()
        .debug_selector(|| "ci-panel".to_owned())
        .size_full()
        .flex()
        .flex_col()
        .typeset(text::CAPTION)
        .child(header)
        .child(
            div()
                .id("ci-panel-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S12)))
                .p(px(f32::from(space::S12)))
                .children(content),
        )
        .into_any_element()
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
    let groups = job_groups(jobs, now).into_iter().map(|group| {
        let drawn = columns(&group, theme, &|_, jobs| {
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
            .gap(px(f32::from(space::S6)))
            .child(
                div()
                    .typeset(text::LABEL_STRONG)
                    .child(group_title(&group, false)),
            )
            .child(drawn)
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

    use ob_gui_api::{Header, HeaderChecks, HeaderJob, HeaderPr, HeaderRepo, JobState};

    use super::{Body, body, elapsed, left, shortlist};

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

    #[test]
    fn the_panel_lists_only_prs_whose_checks_name_jobs() {
        let job = HeaderJob {
            name: "test".to_owned(),
            workflow: "ci".to_owned(),
            state: JobState::Passed,
            url: String::new(),
            started_at: None,
            completed_at: None,
            needs: Vec::new(),
            expected_ms: None,
            tail_ms: None,
        };
        let pr = |number, checks| HeaderPr {
            number,
            checks,
            ..HeaderPr::default()
        };
        let header = |prs| Header {
            repos: vec![HeaderRepo {
                repo: "app".to_owned(),
                prs,
            }],
            ..Header::default()
        };
        let checked = header(vec![
            pr(1, None),
            pr(
                2,
                Some(HeaderChecks {
                    passed: 1,
                    pending: 0,
                    failing: Vec::new(),
                    jobs: vec![job.clone()],
                }),
            ),
        ]);
        let (none, unchecked) = (header(vec![]), header(vec![pr(1, None)]));
        // an older cache counts its checks without naming the jobs
        let counted = header(vec![pr(
            1,
            Some(HeaderChecks {
                passed: 13,
                pending: 0,
                failing: vec!["lint".to_owned()],
                jobs: Vec::new(),
            }),
        )]);
        let jobs = [job];

        assert_eq!(
            [
                body(None),
                body(Some(&none)),
                body(Some(&unchecked)),
                body(Some(&counted)),
                body(Some(&checked)),
            ],
            [
                Body::Said("Reading checks\u{2026}"),
                Body::Said("No pull request here"),
                Body::Said("No checks ran"),
                Body::Said("Job details unavailable"),
                Body::Listed(vec![(
                    "app#2".to_owned(),
                    "app #2 \u{b7} 1/1 passed".to_owned(),
                    &jobs[..]
                )]),
            ]
        );
    }
}
