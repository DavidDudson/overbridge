use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use gpui_component::input::InputState;
use ob_gui_api::{
    Key, Modifiers, Pane as _, Theme, Token,
    metrics::{size, space, text},
};
use ob_gui_views::{
    FINDINGS, GROUPS, LimitRow, Opens, PerfPane, PerfView, PerfWindow, SessionsBy, Toolbar,
    chip_label,
};
use ob_proto::gui::perf::PerfChip;

use crate::context_gauge::ContextGauge;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::segmented_control::SegmentedControl;
use crate::controls::text_field::TextField;
use crate::count_badge::count_badge;
use crate::fonts::Typeset as _;
use crate::perf_machine;
use crate::table_view::Scrolls;
use crate::{lines_view, perf_checks_view, perf_dashboard_view, table_view};

const FOOTER_SHARE: f32 = 0.4;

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
    TurnsPer(bool),
    Problems,
    Chip(PerfChip),
    ClearFilters,
    Column(usize),
    Row(String),
    Key(&'static str, bool),
    Sample(usize, usize, bool),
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
            Self::TurnsPer(workspace) => pane.pick_turns_per(*workspace),
            Self::Problems => pane.toggle_problems(),
            Self::Chip(chip) => pane.toggle_chip(*chip),
            Self::ClearFilters => pane.clear_filters(),
            Self::Column(column) => pane.sort_by(*column),
            Self::Sample(graph, sample, entered) => pane.hover(*graph, *sample, *entered),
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
                        .on_click(move |_, window, cx| pick(Pick::View(view), window, cx))
                        .child(div().flex_1().child(row.label))
                        .children(badge)
                }))
        }))
        .into_any_element()
}

fn toggle(
    id: (&'static str, usize),
    label: String,
    (picked, on): (Pick, bool),
    theme: &Theme,
    pick: &OnPick,
) -> Button {
    let pick = Rc::clone(pick);
    let variant = if on {
        Variant::Secondary
    } else {
        Variant::Ghost
    };

    Button::new(id, label, theme)
        .variant(variant)
        .on_click(move |_, window, cx| pick(picked.clone(), window, cx))
}

fn filters(bar: &Toolbar, field: &Entity<InputState>, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let problems = bar.problems.map(|(count, on)| {
        let label = format!("Problems only {count}");
        toggle(
            ("perf-problems", 0),
            label,
            (Pick::Problems, on),
            theme,
            pick,
        )
    });
    let chips = bar.chips.iter().enumerate().map(|(at, (chip, count, on))| {
        let label = format!("{} {count}", chip_label(*chip));
        toggle(
            ("perf-chip", at),
            label,
            (Pick::Chip(*chip), *on),
            theme,
            pick,
        )
    });
    let clear = bar.shown.map(|_| {
        let label = "Clear filters".to_owned();
        toggle(
            ("perf-clear", 0),
            label,
            (Pick::ClearFilters, false),
            theme,
            pick,
        )
    });
    let shown = bar.shown.map(|(shown, held)| {
        div()
            .text_color(paint(Token::InkMuted))
            .child(format!("{shown} of {held}"))
    });

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .child(div().w(px(f32::from(size::PERF_NAV))).child(TextField::new(
            field,
            "Filter rows",
            theme,
        )))
        .children(problems)
        .children(chips)
        .children(clear)
        .child(div().flex_1())
        .children(shown)
        .into_any_element()
}

/// What the turns graph counts, and whether the graphs split by repo.
fn trend_controls(pane: &PerfPane, theme: &Theme, pick: &OnPick) -> [SegmentedControl; 2] {
    let turns = Rc::clone(pick);
    let split = Rc::clone(pick);

    [
        SegmentedControl::new(
            "perf-trends-turns",
            ["Per PR", "Per workspace"],
            usize::from(pane.turns_per_workspace()),
            theme,
        )
        .on_select(move |index, window, cx| turns(Pick::TurnsPer(index == 1), window, cx)),
        SegmentedControl::new(
            "perf-trends-split",
            ["All", "By repo"],
            usize::from(pane.trends_by_repo()),
            theme,
        )
        .on_select(move |index, window, cx| split(Pick::SplitTrends(index == 1), window, cx)),
    ]
}

fn header(pane: &PerfPane, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let view = pane.view_shown();
    let windows = view.windowed().then(|| {
        let selected = PerfWindow::ALL
            .iter()
            .position(|window| *window == pane.window())
            .unwrap_or_default();
        let pick = Rc::clone(pick);
        SegmentedControl::new(
            "perf-window",
            PerfWindow::ALL.map(PerfWindow::name),
            selected,
            theme,
        )
        .on_select(move |index, window, cx| {
            if let Some(picked) = PerfWindow::ALL.get(index) {
                pick(Pick::Window(*picked), window, cx);
            }
        })
    });
    let tabs = (view == PerfView::Findings).then(|| {
        let pick = Rc::clone(pick);
        SegmentedControl::new(
            "perf-findings",
            FINDINGS.map(|(_, name)| name),
            pane.findings_tab(),
            theme,
        )
        .on_select(move |index, window, cx| pick(Pick::Findings(index), window, cx))
    });
    let toggle = pane.all_open().map(|open| {
        let pick = Rc::clone(pick);
        let label = if open { "Close all" } else { "Open all" };
        Button::new("perf-toggle-all", label, theme)
            .variant(Variant::Ghost)
            .on_click(move |_, window, cx| pick(Pick::ToggleAll, window, cx))
    });
    let grouping = (view == PerfView::Sessions).then(|| {
        let selected = SessionsBy::ALL
            .iter()
            .position(|by| *by == pane.sessions_by())
            .unwrap_or_default();
        let pick = Rc::clone(pick);
        SegmentedControl::new(
            "perf-sessions",
            SessionsBy::ALL.map(SessionsBy::label),
            selected,
            theme,
        )
        .on_select(move |index, window, cx| {
            if let Some(by) = SessionsBy::ALL.get(index) {
                pick(Pick::Sessions(*by), window, cx);
            }
        })
    });
    let [turns_per, split] = if view == PerfView::Trends {
        trend_controls(pane, theme, pick).map(Some)
    } else {
        [None, None]
    };
    let reload = {
        let pick = Rc::clone(pick);
        Button::new("perf-reload", "Refresh", theme)
            .variant(Variant::Ghost)
            .on_click(move |_, window, cx| pick(Pick::Reload, window, cx))
    };

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .child(
            div()
                .flex_1()
                .typeset(text::HEADING)
                .text_color(paint(Token::InkBright))
                .child(view.label()),
        )
        .children(tabs)
        .children(grouping)
        .children(turns_per)
        .children(split)
        .children(windows)
        .children(toggle)
        .child(reload)
        .into_any_element()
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

pub(crate) fn screen(
    pane: &PerfPane,
    theme: &Theme,
    widgets: &Widgets,
    pick: impl Fn(Pick, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let pick: OnPick = Rc::new(pick);
    let Widgets { scrolls, filter } = widgets;
    let notes = pane.notes();
    let footer = pane.footer();
    let gauges = pane.limits();
    let machine = pane.machine().map(|panel| {
        let pick = Rc::clone(&pick);
        let on_hover: perf_machine::OnHover = Rc::new(move |graph, sample, entered, window, cx| {
            pick(Pick::Sample(graph, sample, entered), window, cx);
        });
        perf_machine::machine(&panel, theme, &on_hover)
    });
    let (rows, reach) = (pane.trends(), pane.reach());
    let trends = (rows.is_some() || reach.is_some()).then(|| {
        let reach = reach.map(|panel| {
            let chips = panel.stages.iter().enumerate().map(|(at, (stage, on))| {
                toggle(
                    ("perf-stage", at),
                    stage.clone(),
                    (Pick::ToggleStage(stage.clone()), *on),
                    theme,
                    &pick,
                )
                .into_any_element()
            });

            (chips.collect(), panel)
        });
        let pick = Rc::clone(&pick);
        let on_hover: perf_machine::OnHover = Rc::new(move |graph, sample, entered, window, cx| {
            pick(Pick::Sample(graph, sample, entered), window, cx);
        });
        perf_machine::trends(&rows.unwrap_or_default(), reach, theme, &on_hover)
    });
    let table = pane.table().map(|table| {
        let column = Rc::clone(&pick);
        let row = Rc::clone(&pick);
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
            let open = Rc::clone(&pick);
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
        .child(nav(pane, theme, &pick))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(header(pane, theme, &pick))
                .children(
                    pane.toolbar()
                        .map(|bar| filters(&bar, filter, theme, &pick)),
                )
                .children((!notes.is_empty()).then(|| lines_view::listed(&notes, theme)))
                .children(table)
                .children(machine)
                .children(trends)
                .children(dashboard)
                .children((!gauges.is_empty()).then(|| limits(&gauges, theme)))
                .children(
                    (pane.view_shown() == PerfView::Checks)
                        .then(|| perf_checks_view::bar(pane.checks(), theme, &pick))
                        .flatten(),
                )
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
