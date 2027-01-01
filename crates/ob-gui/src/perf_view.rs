use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::{
    ControlId, PERF_CHIP, PERF_CLEAR, PERF_FINDINGS_CATEGORIES, PERF_FINDINGS_REVIEWERS,
    PERF_FINDINGS_SOURCES, PERF_GRAPH_REPO, PERF_GRAPH_STAGE, PERF_PROBLEMS, PERF_RELOAD,
    PERF_SESSIONS_REPO, PERF_SESSIONS_WORKSPACE, PERF_SPLIT_ALL, PERF_SPLIT_REPO, PERF_STAGE,
    PERF_TOGGLE_ALL, PERF_TURNS_PER_PR, PERF_TURNS_PER_WORKSPACE, PERF_VIEW, PERF_WINDOW_ALL,
    PERF_WINDOW_DAY, PERF_WINDOW_HOUR, PERF_WINDOW_WEEK,
};
use ob_gui_api::{
    Key, Modifiers, Pane as _, Theme, Token,
    metrics::{size, space},
};
use ob_gui_views::{
    FINDINGS, GROUPS, LimitRow, Opens, PerfPane, PerfView, PerfWindow, SessionsBy, Toolbar,
    chip_label,
};
use ob_proto::gui::perf::PerfChip;

use crate::click_log::Press as _;
use crate::context_gauge::ContextGauge;
use crate::controls::clickable::Clickable as _;
use crate::controls::text_field::TextField;
use crate::controls::view_header::{Control, OnChoice, OnPress, ViewHeader, press_entry};
use crate::count_badge::count_badge;
use crate::perf_machine;
use crate::table_view::Scrolls;
use crate::{lines_view, perf_dashboard_view, table_view};

const FOOTER_SHARE: f32 = 0.4;
const TURNS_PER_CONTROLS: [ControlId; 2] = [PERF_TURNS_PER_PR, PERF_TURNS_PER_WORKSPACE];
const SPLIT_CONTROLS: [ControlId; 2] = [PERF_SPLIT_ALL, PERF_SPLIT_REPO];
const FINDINGS_CONTROLS: [ControlId; 3] = [
    PERF_FINDINGS_SOURCES,
    PERF_FINDINGS_REVIEWERS,
    PERF_FINDINGS_CATEGORIES,
];
const SESSIONS_CONTROLS: [ControlId; 2] = [PERF_SESSIONS_WORKSPACE, PERF_SESSIONS_REPO];
const WINDOW_CONTROLS: [ControlId; 4] = [
    PERF_WINDOW_HOUR,
    PERF_WINDOW_DAY,
    PERF_WINDOW_WEEK,
    PERF_WINDOW_ALL,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pick {
    View(PerfView),
    Open(Opens),
    Window(PerfWindow),
    Reload,
    ToggleAll,
    Findings(usize),
    Sessions(SessionsBy),
    SplitTrends(bool),
    ToggleStage(String),
    GraphRepo(Option<String>),
    GraphStage(Option<String>),
    TurnsPer(bool),
    Problems,
    Chip(PerfChip),
    ClearFilters,
    Column(usize),
    Row(String),
    Key(&'static str, bool),
}

impl Pick {
    pub(crate) fn apply(&self, pane: &mut PerfPane) {
        match self {
            Self::View(view) => pane.show(*view),
            Self::Open(opens) => pane.open(*opens),
            Self::Window(window) => pane.set_window(*window),
            Self::Reload => pane.reload(),
            Self::ToggleAll => pane.toggle_all(),
            Self::Findings(tab) => pane.pick_findings(*tab),
            Self::Sessions(by) => pane.group_sessions(*by),
            Self::SplitTrends(by_repo) => pane.split_trends(*by_repo),
            Self::ToggleStage(stage) => pane.toggle_stage(stage),
            Self::GraphRepo(repo) => pane.pick_graph_repo(repo.clone()),
            Self::GraphStage(stage) => pane.pick_graph_stage(stage.clone()),
            Self::TurnsPer(workspace) => pane.pick_turns_per(*workspace),
            Self::Problems => pane.toggle_problems(),
            Self::Chip(chip) => pane.toggle_chip(*chip),
            Self::ClearFilters => pane.clear_filters(),
            Self::Column(column) => pane.sort_by(*column),
            Self::Row(id) => pane.select(id),
            Self::Key(name, shift) => {
                pane.key(&Key {
                    name: (*name).to_owned(),
                    modifiers: if *shift {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    },
                });
            }
        }
    }
}

pub(crate) type OnPick = Rc<dyn Fn(Pick, &mut Window, &mut App)>;

fn nav(pane: &PerfPane, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let shown = pane.view_shown();

    div()
        .id("perf-views")
        .w(px(f32::from(size::PERF_NAV)))
        .flex_none()
        .h_full()
        .overflow_y_scroll()
        .py(px(f32::from(space::S8)))
        .border_r_1()
        .border_color(paint(Token::Line))
        .children(GROUPS.iter().map(|(group, views)| {
            div()
                .flex()
                .flex_col()
                .pb(px(f32::from(space::S12)))
                .child(
                    div()
                        .px(px(f32::from(space::S12)))
                        .text_color(paint(Token::InkMuted))
                        .child(*group),
                )
                .children(views.iter().map(|row| {
                    let pick = Rc::clone(pick);
                    let view = row.view;
                    let on = view == shown;
                    let problems = pane.problem_count(view);
                    let badge = (problems > 0)
                        .then(|| count_badge(problems).text_color(paint(Token::StatusAttention)));
                    let (fill, ink) = if on {
                        (Token::Selected, Token::InkBright)
                    } else {
                        (Token::Deck, Token::Ink)
                    };
                    div()
                        .id(row.label)
                        .h(px(f32::from(size::ROW)))
                        .flex()
                        .items_center()
                        .px(px(f32::from(space::S12)))
                        .whitespace_nowrap()
                        .bg(paint(fill))
                        .text_color(paint(ink))
                        .clickable_unless(on, theme)
                        .on_press(PERF_VIEW, move |_, window, cx| {
                            pick(Pick::View(view), window, cx);
                        })
                        .child(div().flex_1().child(row.label))
                        .children(badge)
                }))
        }))
        .into_any_element()
}

fn pressing(pick: &OnPick, picked: Pick) -> OnPress {
    let pick = Rc::clone(pick);
    Rc::new(move |window, cx| pick(picked.clone(), window, cx))
}

fn field_control(field: &Entity<InputState>, theme: &Theme) -> Control {
    Control {
        width: f32::from(size::PERF_NAV),
        inline: div()
            .w(px(f32::from(size::PERF_NAV)))
            .child(TextField::new(field, "Filter rows", theme).bare())
            .into_any_element(),
        entries: Vec::new(),
    }
}

fn narrowing(bar: &Toolbar, theme: &Theme, pick: &OnPick) -> Vec<Control> {
    let problems = bar.problems.map(|(count, on)| {
        let label = format!("Problems only {count}");
        let on_press = pressing(pick, Pick::Problems);
        Control::button(
            (("perf-problems", 0_usize), PERF_PROBLEMS),
            label,
            Some(on),
            theme,
            &on_press,
        )
    });
    let chips = bar.chips.iter().enumerate().map(|(at, (chip, count, on))| {
        let label = format!("{} {count}", chip_label(*chip));
        let on_press = pressing(pick, Pick::Chip(*chip));
        Control::button(
            (("perf-chip", at), PERF_CHIP),
            label,
            Some(*on),
            theme,
            &on_press,
        )
    });
    let clear = bar.shown.map(|_| {
        let label = "Clear filters".to_owned();
        let on_press = pressing(pick, Pick::ClearFilters);
        Control::button(
            (("perf-clear", 0_usize), PERF_CLEAR),
            label,
            None,
            theme,
            &on_press,
        )
    });

    problems.into_iter().chain(chips).chain(clear).collect()
}

/// What the turns graph counts, and whether the graphs split by repo.
fn trend_controls(pane: &PerfPane, theme: &Theme, pick: &OnPick) -> [Control; 2] {
    let choice = |group: (&'static str, &[ControlId; 2]),
                  labels: &[&'static str; 2],
                  on: bool,
                  picked: fn(bool) -> Pick| {
        let pick = Rc::clone(pick);
        let on_select: OnChoice = Rc::new(move |at, window, cx| pick(picked(at == 1), window, cx));
        Control::choice(group, labels, usize::from(on), theme, &on_select)
    };

    [
        choice(
            ("perf-trends-turns", &TURNS_PER_CONTROLS),
            &["Per PR", "Per workspace"],
            pane.turns_per_workspace(),
            Pick::TurnsPer,
        ),
        choice(
            ("perf-trends-split", &SPLIT_CONTROLS),
            &["All", "By repo"],
            pane.trends_by_repo(),
            Pick::SplitTrends,
        ),
    ]
}

/// The repo then the stage the graph above the table is narrowed to, one button a choice.
fn flow_controls(pane: &PerfPane, theme: &Theme, pick: &OnPick) -> Vec<Control> {
    type Group = (
        &'static str,
        ControlId,
        &'static str,
        fn(Option<String>) -> Pick,
    );

    let Some(panel) = pane.flow() else {
        return Vec::new();
    };
    let repos: Group = (
        "perf-graph-repo",
        PERF_GRAPH_REPO,
        "All repos",
        Pick::GraphRepo,
    );
    let stages: Group = (
        "perf-graph-stage",
        PERF_GRAPH_STAGE,
        "All stages",
        Pick::GraphStage,
    );

    [(&panel.repos, repos), (&panel.stages, stages)]
        .into_iter()
        .flat_map(|(choices, (name, id, all, pick_of))| {
            choices.iter().enumerate().map(move |(at, (choice, on))| {
                Control::button(
                    ((name, at), id),
                    choice.clone().unwrap_or_else(|| all.to_owned()),
                    Some(*on),
                    theme,
                    &pressing(pick, pick_of(choice.clone())),
                )
            })
        })
        .collect()
}

/// The header: the row filter, the view's own switches, then what narrows it. The list beside it names
/// the view.
pub(crate) fn header(
    pane: &PerfPane,
    theme: &Theme,
    widgets: &Widgets,
    pick: &OnPick,
) -> ViewHeader {
    let view = pane.view_shown();
    let bar = pane.toolbar();
    let field = bar.as_ref().map(|_| field_control(&widgets.filter, theme));
    let findings = (view == PerfView::Findings).then(|| {
        let picked = Rc::clone(pick);
        let on_select: OnChoice =
            Rc::new(move |at, window, cx| picked(Pick::Findings(at), window, cx));
        Control::choice(
            ("perf-findings", &FINDINGS_CONTROLS),
            &FINDINGS.map(|(_, name)| name),
            pane.findings_tab(),
            theme,
            &on_select,
        )
    });
    let grouping = (view == PerfView::Sessions).then(|| {
        let selected = SessionsBy::ALL
            .iter()
            .position(|by| *by == pane.sessions_by())
            .unwrap_or_default();
        let picked = Rc::clone(pick);
        let on_select: OnChoice = Rc::new(move |at, window, cx| {
            if let Some(by) = SessionsBy::ALL.get(at) {
                picked(Pick::Sessions(*by), window, cx);
            }
        });
        Control::choice(
            ("perf-sessions", &SESSIONS_CONTROLS),
            &SessionsBy::ALL.map(SessionsBy::label),
            selected,
            theme,
            &on_select,
        )
    });
    let [turns_per, split] = if view == PerfView::Trends {
        trend_controls(pane, theme, pick).map(Some)
    } else {
        [None, None]
    };
    let windows = view.windowed().then(|| {
        let selected = PerfWindow::ALL
            .iter()
            .position(|window| *window == pane.window())
            .unwrap_or_default();
        let picked = Rc::clone(pick);
        let on_select: OnChoice = Rc::new(move |at, window, cx| {
            if let Some(chosen) = PerfWindow::ALL.get(at) {
                picked(Pick::Window(*chosen), window, cx);
            }
        });
        Control::choice(
            ("perf-window", &WINDOW_CONTROLS),
            &PerfWindow::ALL.map(PerfWindow::name),
            selected,
            theme,
            &on_select,
        )
    });
    let toggle_all = pane.all_open().map(|open| {
        let label = if open { "Close all" } else { "Open all" };
        press_entry(
            label,
            None,
            PERF_TOGGLE_ALL,
            &pressing(pick, Pick::ToggleAll),
        )
    });
    let reload = press_entry("Refresh", None, PERF_RELOAD, &pressing(pick, Pick::Reload));
    let narrowed = bar.as_ref().map(|bar| narrowing(bar, theme, pick));

    ViewHeader {
        controls: field
            .into_iter()
            .chain(findings)
            .chain(grouping)
            .chain(turns_per)
            .chain(split)
            .chain(windows)
            .chain(flow_controls(pane, theme, pick))
            .chain(narrowed.into_iter().flatten())
            .collect(),
        menu: toggle_all.into_iter().chain([reload]).collect(),
        hint: bar
            .and_then(|bar| bar.shown)
            .map(|(shown, held)| format!("{shown} of {held}")),
        ..ViewHeader::default()
    }
}

fn limits(rows: &[LimitRow], theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_t_1()
        .border_color(paint(Token::Line))
        .child(
            div()
                .text_color(paint(Token::InkBright))
                .child("Claude's limits"),
        )
        .children(rows.iter().map(|row| {
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S2)))
                .child(div().text_color(paint(Token::InkMuted)).child(row.label))
                .children(
                    row.outlook
                        .clone()
                        .map(|outlook| div().text_color(paint(Token::InkMuted)).child(outlook)),
                )
                .child(row.used_pct.map_or_else(
                    || {
                        div()
                            .text_color(paint(Token::InkMuted))
                            .child(row.text.clone())
                            .into_any_element()
                    },
                    |used| ContextGauge::new(theme, used, 100, row.text.clone()).into_any_element(),
                ))
        }))
        .into_any_element()
}

/// What the tab keeps between frames.
pub(crate) struct Widgets {
    pub(crate) scrolls: Scrolls,
    pub(crate) filter: Entity<InputState>,
}

impl Widgets {
    pub(crate) fn new(filter: Entity<InputState>) -> Self {
        Self {
            scrolls: Scrolls::default(),
            filter,
        }
    }
}

/// The Checks view: the view list beside the checks screen, which brings its own header.
pub(crate) fn hosting(
    pane: &PerfPane,
    theme: &Theme,
    pick: &OnPick,
    board: AnyElement,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .child(nav(pane, theme, pick))
        .child(div().flex_1().min_w_0().h_full().child(board))
        .into_any_element()
}

pub(crate) fn screen(
    pane: &PerfPane,
    theme: &Theme,
    widgets: &Widgets,
    header: Div,
    pick: &OnPick,
) -> AnyElement {
    let Widgets { scrolls, .. } = widgets;
    let notes = pane.notes();
    let footer = pane.footer();
    let gauges = pane.limits();
    let machine = pane
        .machine()
        .map(|panel| perf_machine::machine(&panel, theme));
    let (rows, reach) = (pane.trends(), pane.reach());
    let trends = (rows.is_some() || reach.is_some()).then(|| {
        let reach = reach.map(|panel| {
            let chips = panel.stages.iter().enumerate().map(|(at, (stage, on))| {
                let on_press = pressing(pick, Pick::ToggleStage(stage.clone()));
                Control::button(
                    (("perf-stage", at), PERF_STAGE),
                    stage.clone(),
                    Some(*on),
                    theme,
                    &on_press,
                )
                .inline
            });

            (chips.collect(), panel)
        });
        perf_machine::trends(&rows.unwrap_or_default(), reach, theme)
    });
    let flow = pane.flow().map(|panel| perf_machine::flow(&panel, theme));
    let table = pane.table().map(|table| {
        let column = Rc::clone(pick);
        let row = Rc::clone(pick);
        table_view::table(
            &table,
            theme,
            scrolls,
            move |at, window, cx| column(Pick::Column(at), window, cx),
            move |id, window, cx| row(Pick::Row(id.to_owned()), window, cx),
        )
    });

    let dashboard = pane
        .dashboard()
        .filter(|found| !found.tiles.is_empty())
        .map(|found| {
            let open = Rc::clone(pick);
            perf_dashboard_view::dashboard(
                &found,
                pane.section(),
                theme,
                &scrolls.rows,
                move |opens, window, cx| open(Pick::Open(opens), window, cx),
            )
        });

    div()
        .size_full()
        .flex()
        .child(nav(pane, theme, pick))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .children((!notes.is_empty()).then(|| lines_view::listed(&notes, theme)))
                .children(flow)
                .children(table)
                .children(machine)
                .children(trends)
                .children(dashboard)
                .children((!gauges.is_empty()).then(|| limits(&gauges, theme)))
                .children((!footer.is_empty()).then(|| {
                    div()
                        .id("perf-footer")
                        .flex_none()
                        .max_h(relative(FOOTER_SHARE))
                        .overflow_y_scroll()
                        .child(lines_view::listed_wrapping(&footer, theme))
                })),
        )
        .into_any_element()
}
