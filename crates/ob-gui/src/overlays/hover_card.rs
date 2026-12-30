//! Takes no pointer input and no focus.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Div, IntoElement, ParentElement as _, Styled as _, div, px, relative, rgb};
use gpui_component::{Icon, Sizable as _};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{
    Activity, Card, Ci, CiMark, CiState, Claim, HeaderJob, HoldFace, LastTurn, StepList, Theme,
    Token,
};
use ob_state::{Group, Segment, StageGroup, segments};

use super::surface;
use crate::ci_view;
use crate::context_gauge::ContextGauge;
use crate::fonts::Typeset as _;
use crate::hold;
use crate::indicators::{Indicator, indicators};
use crate::indicators_view;
use crate::step_list::rows;
use crate::workspace_card::{PriorityMark, priority_mark, segment_token};

/// In the order `segments` returns.
const STAGES: [&str; 11] = [
    "Plan",
    "Implement",
    "Check",
    "Review",
    "PR",
    "CI",
    "AI review",
    "Human review",
    "Sync",
    "Mergeable",
    "Merged",
];
/// The mergeable gate reads `ready` once everything before it is settled.
const MERGEABLE: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StageRow {
    name: &'static str,
    segment: Segment,
    word: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HoverLook {
    title: String,
    /// `repo · branch`.
    repos: Vec<String>,
    link: Option<String>,
    state: Option<String>,
    priority: Option<PriorityMark>,
    stages: Vec<(&'static str, Vec<StageRow>)>,
    /// Stands in for the stages.
    steps: Option<StepList>,
    checks: Option<String>,
    ci: Option<CiMark>,
    /// The jobs of each claimed PR, named by its repo when more than one has any.
    graphs: Vec<(Option<String>, Vec<HeaderJob>)>,
    context: Option<u64>,
    turn: Option<String>,
    indicators: [Indicator; 4],
    hold: Option<HoldFace>,
}

fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

const fn group_name(group: StageGroup) -> &'static str {
    match group {
        StageGroup::Local => "Local",
        StageGroup::Remote => "Remote",
        StageGroup::People => "People",
        StageGroup::Land => "Land",
    }
}

fn stages(card: &Card) -> Vec<(&'static str, Vec<StageRow>)> {
    let Some(progress) = &card.face.progress else {
        return Vec::new();
    };
    let rows: Vec<(StageGroup, StageRow)> = segments(&progress.cells)
        .into_iter()
        .zip(STAGES)
        .enumerate()
        .map(|(at, ((group, segment), name))| {
            let word = match segment {
                Segment::NotReached if at == MERGEABLE && progress.mergeable => "ready",
                Segment::NotReached => "not reached",
                Segment::Running => "running",
                Segment::Failed => "failed",
                Segment::Done | Segment::Merged => "done",
            };
            let row = StageRow {
                name,
                segment,
                word,
            };

            (group, row)
        })
        .collect();

    rows.chunk_by(|one, next| one.0 == next.0)
        .filter_map(|run| {
            let group = run.first()?.0;
            let rows = run.iter().map(|(_, row)| row.clone()).collect();

            Some((group_name(group), rows))
        })
        .collect()
}

/// Failing names first, then whether any still run.
fn checks(card: &Card) -> Option<String> {
    let claims = || card.claims.iter().filter(|claim| claim.pr.is_some());
    claims().next()?;
    let failing: Vec<String> = claims()
        .flat_map(|claim| claim.failing.iter().map(|name| one_line(name)))
        .collect();
    let any = |ci| claims().any(|claim| claim.ci == Some(ci));
    let all = |ci| claims().all(|claim| claim.ci == Some(ci));

    Some(if !failing.is_empty() {
        format!("failing: {}", failing.join(", "))
    } else if any(Ci::Failing) {
        "failing".to_owned()
    } else if any(Ci::Pending) {
        "running".to_owned()
    } else if all(Ci::Passing) {
        "passed".to_owned()
    } else {
        "unknown".to_owned()
    })
}

fn graphs(claims: &[Claim]) -> Vec<(Option<String>, Vec<HeaderJob>)> {
    let listed = || {
        claims
            .iter()
            .filter(|claim| claim.pr.is_some() && !claim.job_list.is_empty())
    };
    let several = listed().nth(1).is_some();

    listed()
        .map(|claim| {
            let repo = several.then(|| one_line(&claim.repo));

            (repo, claim.job_list.clone())
        })
        .collect()
}

fn link_line(item: &str, url: &str) -> String {
    let place = if url.starts_with("https://github.com/") {
        "on GitHub"
    } else {
        "in the tracker"
    };

    format!("{item} {place}")
}

/// A turn with no end is running only while its agent is at work; an interrupted one has no time to show.
fn turn_line(turn: LastTurn, busy: bool) -> String {
    let noun = if turn.edits == 1 { "edit" } else { "edits" };
    let edits = format!("{} {noun}", turn.edits);
    let time = turn.ms.map_or_else(
        || busy.then(|| "running".to_owned()),
        |ms| {
            let seconds = ms / 1000;
            Some(format!("{}m{:02}s", seconds / 60, seconds % 60))
        },
    );

    match time {
        Some(time) => format!("{time} · {edits}"),
        None => edits,
    }
}

impl HoverLook {
    pub(crate) fn of(card: &Card) -> Self {
        let face = &card.face;

        Self {
            title: one_line(face.title.as_deref().unwrap_or(&card.ws)),
            repos: card
                .claims
                .iter()
                .map(|claim| {
                    claim.branch.as_ref().map_or_else(
                        || one_line(&claim.repo),
                        |branch| one_line(&format!("{} · {branch}", claim.repo)),
                    )
                })
                .collect(),
            link: face
                .item
                .as_deref()
                .zip(face.item_url.as_deref())
                .map(|(item, url)| link_line(item, url)),
            state: card
                .group
                .as_deref()
                .and_then(Group::from_key)
                .map(|group| {
                    face.state_look
                        .label
                        .clone()
                        .unwrap_or_else(|| group.label().to_owned())
                }),
            priority: priority_mark(face),
            stages: face
                .steps
                .as_ref()
                .map_or_else(|| stages(card), |_| Vec::new()),
            steps: face.steps.clone(),
            checks: checks(card),
            ci: CiMark::of_claims(&card.claims),
            graphs: graphs(&card.claims),
            context: face.context.map(|context| context.pct),
            turn: face
                .turn
                .map(|turn| turn_line(turn, card.activity == Activity::Busy)),
            indicators: indicators(face),
            hold: face.hold.clone(),
        }
    }
}

fn ink(theme: &Theme, token: Token) -> gpui::Rgba {
    rgb(theme.color(token).hex())
}

fn part(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(f32::from(space::S6)))
        .pt(px(f32::from(space::S8)))
        .mt(px(f32::from(space::S8)))
        .border_t_1()
        .border_color(ink(theme, Token::Line))
}

fn labelled(label: &'static str, value: impl IntoElement, theme: &Theme) -> Div {
    div()
        .flex()
        .gap(px(f32::from(space::S8)))
        .child(
            div()
                .flex_none()
                .w(px(f32::from(size::HOVER_LABEL)))
                .text_color(ink(theme, Token::InkMuted))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value))
}

fn stage_group(name: &'static str, rows: Vec<StageRow>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .w(relative(0.5))
        .pr(px(f32::from(space::S8)))
        .child(div().text_color(ink(theme, Token::InkMuted)).child(name))
        .children(rows.into_iter().map(|row| {
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S6)))
                .child(
                    div()
                        .flex_none()
                        .w(px(f32::from(size::TRACK_STEP)))
                        .h(px(f32::from(size::TRACK)))
                        .bg(ink(theme, segment_token(row.segment))),
                )
                .child(row.name)
                .child(
                    div()
                        .ml_auto()
                        .text_color(ink(theme, Token::InkMuted))
                        .child(row.word),
                )
        }))
}

fn job_part(graphs: &[(Option<String>, Vec<HeaderJob>)], theme: &Theme) -> Option<Div> {
    (!graphs.is_empty()).then(|| {
        let now = crate::status_bar::epoch_ms();
        let muted = ink(theme, Token::InkMuted);

        part(theme).children(graphs.iter().map(|(repo, jobs)| {
            div()
                .children(repo.clone().map(|repo| div().text_color(muted).child(repo)))
                .child(ci_view::mini_graph(jobs, now, theme))
        }))
    })
}

fn hold_part(hold: &HoldFace, theme: &Theme) -> Div {
    let (mark, token) = hold::icon(hold.kind);
    let icon = Icon::new(mark)
        .with_size(px(f32::from(size::PRIORITY_ICON)))
        .text_color(ink(theme, token));
    let why = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .child(icon)
        .child(hold.why);
    let waits = (!hold.waits.is_empty()).then(|| {
        let lines = hold.waits.iter().map(|one| {
            div()
                .when(one.url.is_some(), |line| {
                    line.underline().text_color(ink(theme, Token::InkBright))
                })
                .child(one.text.clone())
        });

        labelled("Waits on", div().children(lines), theme)
    });
    let since = hold.since.map(|at| {
        labelled(
            "Since",
            hold::since(at, crate::status_bar::epoch_ms()),
            theme,
        )
    });

    part(theme)
        .child(why)
        .children(waits)
        .children(since)
        .child(labelled("Thaw", hold.thaws, theme))
}

/// Only a graph widens the card, so long text still wraps or truncates.
fn width(graphs: &[(Option<String>, Vec<HeaderJob>)]) -> f32 {
    let padding = f32::from(space::S12).mul_add(2.0, 2.0);

    graphs
        .iter()
        .map(|(_, jobs)| ci_view::mini_width(jobs) + padding)
        .fold(f32::from(size::HOVER_CARD), f32::max)
}

pub(crate) fn hover_card(look: HoverLook, theme: &Theme) -> AnyElement {
    let muted = ink(theme, Token::InkMuted);
    let priority = look.priority.map(|mark| {
        div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S4)))
            .child(
                Icon::new(mark.icon)
                    .with_size(px(f32::from(size::PRIORITY_ICON)))
                    .text_color(ink(theme, mark.ink)),
            )
            .child(mark.name)
    });
    let head = div()
        .flex()
        .flex_wrap()
        .gap(px(f32::from(space::S12)))
        .py(px(f32::from(space::S6)))
        .children(look.link.map(|link| {
            div()
                .underline()
                .text_color(ink(theme, Token::InkBright))
                .child(link)
        }))
        .children(look.state)
        .children(priority);
    let stages = (!look.stages.is_empty()).then(|| {
        part(theme).flex_row().flex_wrap().children(
            look.stages
                .into_iter()
                .map(|(name, rows)| stage_group(name, rows, theme)),
        )
    });
    let steps = look.steps.map(|steps| {
        part(theme)
            .child(labelled("Steps", steps.count(), theme))
            .child(rows(&steps, look.ci, theme))
    });
    let context = look.context.map(|pct| {
        let gauge = ContextGauge::new(theme, pct, 100, format!("{pct}%"));

        labelled("Context", gauge, theme)
    });
    let facts = part(theme)
        .children(match (look.ci, look.checks) {
            // the icon stands for the word; only the failing names are worth a line beside it
            (Some(mark), words) => Some(labelled(
                "CI checks",
                div()
                    .flex()
                    .gap(px(f32::from(space::S6)))
                    .child(ci_view::mark(mark, theme))
                    .children(words.filter(|_| mark.state == CiState::Failed)),
                theme,
            )),
            (None, words) => words.map(|line| labelled("CI checks", div().child(line), theme)),
        })
        .children(context)
        .children(look.turn.map(|line| labelled("Last turn", line, theme)))
        .child(
            div()
                .flex()
                .gap(px(f32::from(space::S12)))
                .children(look.indicators.map(|one| indicators_view::mark(one, theme))),
        );

    surface(div(), theme, radius::POPUP)
        .flex()
        .flex_col()
        .w(px(width(&look.graphs)))
        .p(px(f32::from(space::S12)))
        .typeset(text::CAPTION)
        .text_color(ink(theme, Token::Ink))
        .child(
            div()
                .typeset(text::HEADING)
                .text_color(ink(theme, Token::InkBright))
                .child(look.title),
        )
        .children(look.repos.into_iter().map(|line| {
            div()
                .truncate()
                .typeset(text::READOUT)
                .text_color(muted)
                .child(line)
        }))
        .child(head)
        .children(look.hold.map(|hold| hold_part(&hold, theme)))
        .children(stages)
        .children(steps)
        .child(facts)
        .children(job_part(&look.graphs, theme))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use ob_gui_api::{
        Activity, Card, Ci, Claim, Face, HeaderJob, JobState, LastTurn, Progress, StepList,
    };
    use pretty_assertions::assert_eq;

    use super::{HoverLook, size, turn_line, width};

    fn card(claims: Vec<Claim>, face: Face) -> Card {
        Card {
            ws: "ws1".to_owned(),
            activity: Activity::Busy,
            claims,
            iceboxed: false,
            blocked: false,
            review: false,
            group: Some("burning-tokens".to_owned()),
            waiting_since: None,
            since: None,
            background: false,
            face,
            block: None,
            tasks: None,
        }
    }

    fn claim(ci: Option<Ci>, failing: &[&str]) -> Claim {
        Claim {
            repo: "app".to_owned(),
            branch: Some("feat/1-x".to_owned()),
            pr: Some(7),
            ci,
            failing: failing.iter().map(|&name| name.to_owned()).collect(),
            jobs: None,
            stack: Vec::new(),
            job_list: Vec::new(),
        }
    }

    #[test]
    fn each_listed_pr_has_a_graph_named_by_repo_only_among_several() {
        let listed = |repo: &str| Claim {
            repo: repo.to_owned(),
            stack: Vec::new(),
            job_list: vec![HeaderJob {
                name: "test".to_owned(),
                workflow: String::new(),
                state: JobState::Running,
                url: String::new(),
                started_at: None,
                completed_at: None,
                needs: Vec::new(),
                expected_ms: None,
                tail_ms: None,
            }],
            ..claim(None, &[])
        };
        let names = |claims: Vec<Claim>| -> Vec<Option<String>> {
            HoverLook::of(&card(claims, Face::default()))
                .graphs
                .into_iter()
                .map(|(repo, _)| repo)
                .collect()
        };

        assert_eq!(names(vec![listed("app"), claim(None, &[])]), [None]);
        assert_eq!(
            names(vec![listed("app"), listed("web")]),
            [Some("app".to_owned()), Some("web".to_owned())]
        );
    }

    #[test]
    fn only_a_chain_of_needs_widens_the_card() {
        let job = |name: &str, needs: &[&str]| HeaderJob {
            name: name.to_owned(),
            workflow: "CI".to_owned(),
            state: JobState::Passed,
            url: String::new(),
            started_at: None,
            completed_at: None,
            needs: needs.iter().map(|&need| need.to_owned()).collect(),
            expected_ms: None,
            tail_ms: None,
        };
        let chain = vec![job("a", &[]), job("b", &["a"]), job("c", &["b"])];

        assert!(width(&[(None, vec![job("a", &[])])]) <= f32::from(size::HOVER_CARD));
        assert!(width(&[(None, chain)]) > f32::from(size::HOVER_CARD));
    }

    #[test]
    fn a_step_list_takes_the_place_of_the_stages() {
        let steps = StepList {
            done: 1,
            total: 2,
            rows: Vec::new(),
        };
        let face = Face {
            progress: Some(Progress {
                cells: vec!["done".to_owned(); 16],
                current: "check".to_owned(),
                mergeable: false,
                closed: false,
            }),
            steps: Some(steps.clone()),
            ..Face::default()
        };
        let look = HoverLook::of(&card(Vec::new(), face));

        assert_eq!((look.stages.is_empty(), look.steps), (true, Some(steps)));
    }

    #[test]
    fn the_stages_are_named_and_worded_by_group() {
        let cells = (0..16)
            .map(|stage| match stage {
                0 | 1 => "done",
                2 => "running",
                7 => "failed",
                _ => "pending",
            })
            .map(str::to_owned)
            .collect();
        let face = Face {
            progress: Some(Progress {
                cells,
                current: "check".to_owned(),
                mergeable: false,
                closed: false,
            }),
            ..Face::default()
        };
        let shown: Vec<_> = HoverLook::of(&card(Vec::new(), face))
            .stages
            .into_iter()
            .map(|(group, rows)| {
                let rows: Vec<_> = rows.iter().map(|row| (row.name, row.word)).collect();
                (group, rows)
            })
            .collect();
        let idle = "not reached";

        assert_eq!(
            shown,
            [
                (
                    "Local",
                    vec![
                        ("Plan", "done"),
                        ("Implement", "done"),
                        ("Check", "running"),
                        ("Review", idle)
                    ]
                ),
                ("Remote", vec![("PR", idle), ("CI", "failed")]),
                ("People", vec![("AI review", idle), ("Human review", idle)]),
                (
                    "Land",
                    vec![("Sync", idle), ("Mergeable", idle), ("Merged", idle)]
                ),
            ]
        );
    }

    #[test]
    fn checks_name_what_fails_before_saying_anything_else() {
        let cases = [
            (vec![], None),
            (vec![claim(None, &[])], Some("unknown")),
            (vec![claim(Some(Ci::Passing), &[])], Some("passed")),
            (vec![claim(Some(Ci::Pending), &[])], Some("running")),
            (vec![claim(Some(Ci::Failing), &[])], Some("failing")),
            (
                vec![claim(Some(Ci::Passing), &[]), claim(None, &[])],
                Some("unknown"),
            ),
            (
                vec![
                    claim(Some(Ci::Passing), &[]),
                    claim(Some(Ci::Failing), &["lint", "test"]),
                ],
                Some("failing: lint, test"),
            ),
        ];
        for (claims, want) in cases {
            let look = HoverLook::of(&card(claims, Face::default()));

            assert_eq!(look.checks.as_deref(), want);
        }
    }

    #[test]
    fn a_card_with_nothing_has_no_link_and_one_with_unread_counts_them() {
        let empty = HoverLook::of(&card(Vec::new(), Face::default()));
        let unread = HoverLook::of(&card(
            vec![claim(None, &[])],
            Face {
                inbox: 2,
                item: Some("#1".to_owned()),
                item_url: Some("https://github.com/acme/app/issues/1".to_owned()),
                ..Face::default()
            },
        ));

        assert_eq!(
            (empty.title.as_str(), empty.indicators.map(|one| one.count)),
            ("ws1", [0, 0, 0, 0])
        );
        assert_eq!(
            (
                unread.indicators.map(|one| one.count),
                unread.link.as_deref(),
                unread.repos
            ),
            (
                [2, 0, 0, 0],
                Some("#1 on GitHub"),
                vec!["app · feat/1-x".to_owned()]
            )
        );
    }

    #[test]
    fn a_turn_says_its_time_and_edits() {
        let cases = [
            (Some(198_000), 0, true, "3m18s · 0 edits"),
            (Some(5_000), 1, false, "0m05s · 1 edit"),
            (None, 2, true, "running · 2 edits"),
            (None, 2, false, "2 edits"),
        ];
        for (ms, edits, busy, want) in cases {
            assert_eq!(turn_line(LastTurn { ms, edits }, busy), want);
        }
    }
}
