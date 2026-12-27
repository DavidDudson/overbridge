//! The `@checks` screen: tabs, controls, the queue's tiles, usage graphs and the table.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    div, px, rgb, uniform_list,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{radius, size, space, text},
};
use ob_gui_views::{CheckAct, CheckHead, CheckLine, ChecksPane, ChecksScreen, RowActs};

use crate::check_icon::check_icon;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::segmented_control::SegmentedControl;
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::perf_machine;
use crate::tab_strip::{TabItem, TabStrip};
use crate::table_view::one_axis;

const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];
const SPLITS: [&str; 2] = ["Kind", "Workspace"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChecksPick {
    Tab(usize),
    Window(usize),
    Filter(usize),
    Threshold,
    Column(usize),
    Row(String),
    Act(String, CheckAct),
    Answer(bool),
    Sample(usize, usize, bool),
    Split(usize),
}

impl ChecksPick {
    pub(crate) const fn clicked(&self) -> bool {
        !matches!(self, Self::Sample(..))
    }

    pub(crate) fn apply(&self, pane: &mut ChecksPane) {
        match self {
            Self::Tab(at) => pane.pick_view(*at),
            Self::Window(at) => pane.pick_window(*at),
            Self::Filter(at) => pane.pick_filter(*at),
            Self::Threshold => pane.step_threshold(),
            Self::Column(at) => pane.sort_column(*at),
            Self::Row(id) => pane.select(id),
            Self::Act(id, act) => pane.act(id, *act),
            Self::Answer(yes) => pane.answer(*yes),
            Self::Sample(graph, sample, entered) => pane.hover(*graph, *sample, *entered),
            Self::Split(at) => pane.pick_split(*at),
        }
    }
}

type OnPick = Rc<dyn Fn(ChecksPick, &mut Window, &mut App)>;

pub(crate) fn reveal(scroll: &UniformListScrollHandle, row: usize) {
    scroll.scroll_to_item(row, ScrollStrategy::Nearest);
}

pub(crate) fn screen(
    shown: &ChecksScreen,
    theme: &Theme,
    scroll: &UniformListScrollHandle,
    pick: impl Fn(ChecksPick, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let pick: OnPick = Rc::new(pick);
    let paint = |token: Token| rgb(theme.color(token).hex());
    let tab = Rc::clone(&pick);

    if let Some(fault) = &shown.fault {
        lines_view::fault(fault);
    }
    let tabs = TabStrip::new(
        "checks-tabs",
        shown
            .tabs
            .iter()
            .map(|title| TabItem::new(*title))
            .collect(),
        shown.tab,
        theme,
    )
    .on_select(move |at, window, cx| tab(ChecksPick::Tab(at), window, cx));
    let graphs = shown.graphs.as_ref().map(|graphs| {
        let sample = Rc::clone(&pick);
        let on_hover: perf_machine::OnHover = Rc::new(move |graph, at, entered, window, cx| {
            sample(ChecksPick::Sample(graph, at, entered), window, cx);
        });

        div()
            .flex()
            .flex_none()
            .gap(px(f32::from(space::S12)))
            .px(px(f32::from(space::S12)))
            .pb(px(f32::from(space::S8)))
            .children(graphs.iter().enumerate().map(|(at, graph)| {
                perf_machine::graph(at, graph, size::CHECK_GRAPH, theme, &on_hover)
            }))
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(tabs)
        .child(controls(shown, theme, &pick))
        .children((!shown.tiles.is_empty()).then(|| tiles(shown, theme)))
        .children(graphs.is_some().then(|| graph_bar(shown, theme, &pick)))
        .children(graphs)
        .children(
            (!shown.message.is_empty() && shown.confirming.is_none()).then(|| {
                div()
                    .flex_none()
                    .px(px(f32::from(space::S12)))
                    .text_color(paint(Token::Ink))
                    .child(shown.message.clone())
            }),
        )
        .child(table(shown, theme, scroll, &pick))
        .children(
            shown
                .confirming
                .as_ref()
                .map(|question| confirm(question, theme, &pick)),
        )
        .into_any_element()
}

/// What the graphs cover, the split's toggle and its legend.
fn graph_bar(shown: &ChecksScreen, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let split = shown.split.map(|selected| {
        let pick = Rc::clone(pick);

        div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child("By")
            .child(
                SegmentedControl::new("checks-split", SPLITS, selected, theme)
                    .on_select(move |at, window, cx| pick(ChecksPick::Split(at), window, cx)),
            )
    });

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .pb(px(f32::from(space::S8)))
        .text_color(paint(Token::InkMuted))
        .child("Graphs cover finished checks")
        .children(split)
        .children(shown.legend.iter().map(|entry| {
            div()
                .flex()
                .items_center()
                .gap(px(f32::from(space::S4)))
                .child(div().size(px(f32::from(space::S8))).bg(paint(entry.token)))
                .child(entry.label.clone())
                .children(
                    entry
                        .value
                        .clone()
                        .map(|value| div().text_color(paint(Token::InkBright)).child(value)),
                )
        }))
        .into_any_element()
}

fn controls(shown: &ChecksScreen, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let window = shown.window.map(|selected| {
        let pick = Rc::clone(pick);
        SegmentedControl::new("checks-window", WINDOWS, selected, theme)
            .on_select(move |at, window, cx| pick(ChecksPick::Window(at), window, cx))
    });
    let filters = shown.filters.iter().enumerate().map(|(at, (label, on))| {
        let pick = Rc::clone(pick);
        let variant = if *on {
            Variant::Secondary
        } else {
            Variant::Ghost
        };

        Button::new(("checks-filter", at), *label, theme)
            .variant(variant)
            .in_bar()
            .on_click(move |_, window, cx| pick(ChecksPick::Filter(at), window, cx))
    });
    let threshold = shown.threshold.as_ref().map(|label| {
        let pick = Rc::clone(pick);

        Button::new("checks-threshold", label.clone(), theme)
            .in_bar()
            .on_click(move |_, window, cx| pick(ChecksPick::Threshold, window, cx))
    });

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .children(window)
        .children(filters)
        .children(threshold)
        .child(div().flex_1())
        .child(
            div()
                .text_color(paint(Token::InkMuted))
                .child(shown.status.clone()),
        )
        .into_any_element()
}

fn tiles(shown: &ChecksScreen, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .pb(px(f32::from(space::S8)))
        .children(shown.tiles.iter().map(|tile| {
            div()
                .flex_1()
                .px(px(f32::from(space::S12)))
                .py(px(f32::from(space::S8)))
                .border_1()
                .border_color(paint(Token::Line))
                .rounded(px(f32::from(radius::CONTROL)))
                .child(div().text_color(paint(Token::InkMuted)).child(tile.label))
                .child(
                    div()
                        .typeset(text::HEADING)
                        .text_color(paint(tile.token))
                        .child(tile.value.clone()),
                )
        }))
        .into_any_element()
}

/// Every column but the last keeps its width; the last takes the rest.
fn column(at: usize, columns: &[CheckHead]) -> gpui::Div {
    let base = div()
        .px(px(f32::from(space::S8)))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();

    match columns.get(at) {
        Some(head) if at.saturating_add(1) < columns.len() => {
            base.flex_none().w(px(f32::from(if head.numeric {
                size::TABLE_NUMBER
            } else {
                size::TABLE_TEXT
            })))
        }
        _ => base.flex_1().min_w(px(f32::from(size::TABLE_TEXT))),
    }
}

fn head(found: &CheckHead) -> String {
    match found.sorted {
        Some(true) => format!("{} ▼", found.title),
        Some(false) => format!("{} ▲", found.title),
        None => found.title.clone(),
    }
}

fn table(
    shown: &ChecksScreen,
    theme: &Theme,
    scroll: &UniformListScrollHandle,
    pick: &OnPick,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let acting = shown.rows.iter().any(|row| row.acts != RowActs::None);
    let command = shown.command;
    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(f32::from(size::ROW)))
        .border_b_1()
        .border_color(paint(Token::Line))
        .text_color(paint(Token::InkMuted))
        .children(shown.columns.iter().enumerate().map(|(at, found)| {
            let pick = Rc::clone(pick);
            column(at, &shown.columns)
                .id(("checks-column", at))
                .clickable(theme)
                .on_click(move |_, window, cx| pick(ChecksPick::Column(at), window, cx))
                .child(head(found))
        }))
        .when(acting, |header| {
            header.child(div().flex_none().w(px(f32::from(size::CHECK_ACTIONS))))
        });
    let listed = || {
        let (rows, columns) = (shown.rows.clone(), shown.columns.clone());
        let (theme, pick) = (theme.clone(), Rc::clone(pick));

        let list = uniform_list("checks-rows", rows.len(), move |range, _, _| {
            rows.iter()
                .skip(range.start)
                .take(range.len())
                .map(|row| line(row, &columns, (acting, command), &theme, &pick))
                .collect()
        })
        .flex_1()
        .min_h_0()
        .track_scroll(scroll);

        one_axis(list).into_any_element()
    };
    let width = width(&shown.columns, acting);
    let body = shown.empty.as_ref().map_or_else(listed, |empty| {
        div()
            .p(px(f32::from(space::S12)))
            .text_color(paint(Token::InkMuted))
            .child(empty.clone())
            .into_any_element()
    });

    let wide = div()
        .flex()
        .flex_col()
        .size_full()
        .min_w(px(width))
        .children((!shown.columns.is_empty()).then_some(header))
        .child(body);

    one_axis(
        div()
            .id("checks-table")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .mx(px(f32::from(space::S12)))
            .overflow_x_scroll()
            .child(wide),
    )
    .into_any_element()
}

/// The narrowest the table gets before it scrolls sideways.
fn width(columns: &[CheckHead], acting: bool) -> f32 {
    let last = columns.len().saturating_sub(1);
    let cells: f32 = columns
        .iter()
        .enumerate()
        .map(|(at, head)| {
            f32::from(if head.numeric && at < last {
                size::TABLE_NUMBER
            } else {
                size::TABLE_TEXT
            })
        })
        .sum();

    if acting {
        cells + f32::from(size::CHECK_ACTIONS)
    } else {
        cells
    }
}

fn line(
    row: &CheckLine,
    columns: &[CheckHead],
    (acting, command): (bool, Option<usize>),
    theme: &Theme,
    pick: &OnPick,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let select = Rc::clone(pick);
    let id = row.id.clone();
    let acts: &[CheckAct] = match row.acts {
        RowActs::None => &[],
        RowActs::Kill => &[CheckAct::Kill],
        RowActs::MoveAndKill => &[
            CheckAct::Top,
            CheckAct::Up,
            CheckAct::Down,
            CheckAct::Bottom,
            CheckAct::Kill,
        ],
    };
    let buttons = acts.iter().enumerate().map(|(button, act)| {
        let pick = Rc::clone(pick);
        let (id, act) = (row.id.clone(), *act);
        let variant = if act == CheckAct::Kill {
            Variant::Secondary
        } else {
            Variant::Ghost
        };
        let name = SharedString::from(format!("checks-act-{}-{button}", row.id));

        Button::new(name, act.label(), theme)
            .variant(variant)
            .in_bar()
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                pick(ChecksPick::Act(id.clone(), act), window, cx);
            })
    });

    div()
        .id(SharedString::from(format!("checks-row-{}", row.id)))
        .flex()
        .flex_none()
        .w_full()
        .h(px(f32::from(size::CHECK_ROW)))
        .items_center()
        .bg(paint(if row.selected {
            Token::Selected
        } else {
            Token::Deck
        }))
        .clickable_unless(row.selected, theme)
        .on_click(move |_, window, cx| select(ChecksPick::Row(id.clone()), window, cx))
        .children(row.cells.iter().enumerate().map(|(at, cell)| {
            let base = column(at, columns).text_color(paint(row.token));
            if command == Some(at) {
                base.flex()
                    .items_center()
                    .gap(px(f32::from(space::S6)))
                    .child(check_icon(cell, size::CHECK_ICON, row.icon, theme))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(cell.clone()),
                    )
            } else {
                base.child(cell.clone())
            }
        }))
        .when(acting, |line| {
            line.child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(f32::from(space::S4)))
                    .w(px(f32::from(size::CHECK_ACTIONS)))
                    .children(buttons),
            )
        })
        .into_any_element()
}

fn confirm(question: &str, theme: &Theme, pick: &OnPick) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());
    let answer = |id: &'static str, label: &'static str, yes: bool| {
        let pick = Rc::clone(pick);

        Button::new(id, label, theme)
            .on_click(move |_, window, cx| pick(ChecksPick::Answer(yes), window, cx))
    };

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .border_1()
        .border_color(paint(Token::StatusAttention))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(paint(Token::StatusAttention))
                .child(question.to_owned()),
        )
        .child(answer("checks-kill", "Kill check", true).variant(Variant::Danger))
        .child(answer("checks-keep", "Keep it", false).variant(Variant::Ghost))
        .into_any_element()
}
