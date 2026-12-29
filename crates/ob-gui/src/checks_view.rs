//! The `@checks` screen: tabs, controls, the queue's tiles, usage graphs and the table.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, div, px, rgb, uniform_list,
};
use ob_gui_api::control_ids::{
    CHECKS_FILTER, CHECKS_GROUP_CLOSE, CHECKS_GROUP_EXACT, CHECKS_GROUP_TARGET, CHECKS_KEEP,
    CHECKS_KILL_CONFIRM, CHECKS_SELECT, CHECKS_SORT, CHECKS_SPLIT_KIND, CHECKS_SPLIT_WORKSPACE,
    CHECKS_TAB_BASH, CHECKS_TAB_COMMANDS, CHECKS_TAB_QUEUE, CHECKS_TAB_REPL, CHECKS_TAB_RUNS,
    CHECKS_TAB_TARGETS, CHECKS_TAB_TOOLS, CHECKS_THRESHOLD, CHECKS_WINDOW_ALL, CHECKS_WINDOW_DAY,
    CHECKS_WINDOW_HOUR, CHECKS_WINDOW_WEEK, ControlId,
};
use ob_gui_api::{
    Theme, Token,
    metrics::{radius, size, space, text},
};
use ob_gui_views::{CheckAct, CheckHead, CheckLine, ChecksPane, ChecksScreen, RowActs};

use crate::check_icon::check_icon;
use crate::click_log::Press as _;
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::view_header::{
    Control, OnChoice, OnPress, ViewHeader, button_width, press_entry,
};
use crate::fonts::Typeset as _;
use crate::lines_view;
use crate::perf_machine::{self, legend_entry};
use crate::tab_strip::{TabItem, TabStrip};
use crate::table_view::one_axis;

const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];
const WINDOW_CONTROLS: [ControlId; 4] = [
    CHECKS_WINDOW_HOUR,
    CHECKS_WINDOW_DAY,
    CHECKS_WINDOW_WEEK,
    CHECKS_WINDOW_ALL,
];
const TAB_CONTROLS: [ControlId; 7] = [
    CHECKS_TAB_QUEUE,
    CHECKS_TAB_RUNS,
    CHECKS_TAB_TARGETS,
    CHECKS_TAB_COMMANDS,
    CHECKS_TAB_BASH,
    CHECKS_TAB_REPL,
    CHECKS_TAB_TOOLS,
];
const SPLIT_CONTROLS: [ControlId; 2] = [CHECKS_SPLIT_KIND, CHECKS_SPLIT_WORKSPACE];
const GROUPING_CONTROLS: [ControlId; 3] =
    [CHECKS_GROUP_EXACT, CHECKS_GROUP_CLOSE, CHECKS_GROUP_TARGET];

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

pub(crate) type OnPick = Rc<dyn Fn(ChecksPick, &mut Window, &mut App)>;

pub(crate) fn reveal(scroll: &UniformListScrollHandle, row: usize) {
    scroll.scroll_to_item(row, ScrollStrategy::Nearest);
}

pub(crate) fn screen(
    shown: &ChecksScreen,
    theme: &Theme,
    scroll: &UniformListScrollHandle,
    header: Div,
    pick: &OnPick,
) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    if let Some(fault) = &shown.fault {
        lines_view::fault(fault);
    }
    let graphs = shown.graphs.as_ref().map(|graphs| {
        let sample = Rc::clone(pick);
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
        .child(header)
        .children((!shown.tiles.is_empty()).then(|| tiles(shown, theme)))
        .children((graphs.is_some() && !shown.legend.is_empty()).then(|| legend(shown, theme)))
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
        .child(table(shown, theme, scroll, pick))
        .children(
            shown
                .confirming
                .as_ref()
                .map(|question| confirm(question, theme, pick)),
        )
        .into_any_element()
}

/// The split's colours.
fn legend(shown: &ChecksScreen, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .text_color(paint(Token::InkMuted))
        .children(shown.legend.iter().map(|entry| legend_entry(entry, theme)))
        .into_any_element()
}

fn pressing(pick: &OnPick, picked: fn(usize) -> ChecksPick, at: usize) -> OnPress {
    let pick = Rc::clone(pick);
    Rc::new(move |window, cx| pick(picked(at), window, cx))
}

fn choosing(pick: &OnPick, picked: fn(usize) -> ChecksPick) -> OnChoice {
    let pick = Rc::clone(pick);
    Rc::new(move |at, window, cx| pick(picked(at), window, cx))
}

fn tabs(shown: &ChecksScreen, theme: &Theme, pick: &OnPick) -> Control {
    let entries = shown
        .tabs
        .iter()
        .zip(TAB_CONTROLS)
        .enumerate()
        .map(|(at, (title, control))| {
            let on_press = pressing(pick, ChecksPick::Tab, at);
            press_entry(title, Some(at == shown.tab), control, &on_press)
        })
        .collect();
    let items = shown
        .tabs
        .iter()
        .zip(TAB_CONTROLS)
        .map(|(title, control)| TabItem::new(*title).control(control))
        .collect();
    let [first, ..] = TAB_CONTROLS;
    let select = choosing(pick, ChecksPick::Tab);
    let strip = TabStrip::new("checks-tabs", items, shown.tab, theme)
        .on_press(first, move |at, window, cx| select(at, window, cx));
    Control {
        width: shown.tabs.iter().map(|title| button_width(title)).sum(),
        inline: strip.into_any_element(),
        entries,
    }
}

/// Two splits by trend, or three groupings of commands.
fn split_choice(
    splits: &[&'static str],
    selected: usize,
    theme: &Theme,
    pick: &OnPick,
) -> Option<Control> {
    let on_select = choosing(pick, ChecksPick::Split);
    let id = "checks-split";
    match *splits {
        [first, second] => Some(Control::choice(
            (id, &SPLIT_CONTROLS),
            &[first, second],
            selected,
            theme,
            &on_select,
        )),
        [first, second, third] => Some(Control::choice(
            (id, &GROUPING_CONTROLS),
            &[first, second, third],
            selected,
            theme,
            &on_select,
        )),
        _ => None,
    }
}

/// The header: the views, then what narrows the one shown.
pub(crate) fn header(shown: &ChecksScreen, theme: &Theme, pick: &OnPick) -> ViewHeader {
    let window = shown.window.map(|selected| {
        let on_select = choosing(pick, ChecksPick::Window);
        Control::choice(
            ("checks-window", &WINDOW_CONTROLS),
            &WINDOWS,
            selected,
            theme,
            &on_select,
        )
    });
    let filters = shown.filters.iter().enumerate().map(|(at, (label, on))| {
        let on_press = pressing(pick, ChecksPick::Filter, at);
        Control::button(
            (("checks-filter", at), CHECKS_FILTER),
            (*label).to_owned(),
            Some(*on),
            theme,
            &on_press,
        )
    });
    let threshold = shown.threshold.as_ref().map(|label| {
        let on_press = pressing(pick, |_| ChecksPick::Threshold, 0);
        Control::button(
            ("checks-threshold", CHECKS_THRESHOLD),
            label.clone(),
            None,
            theme,
            &on_press,
        )
    });
    let split = shown
        .split
        .and_then(|selected| split_choice(shown.splits, selected, theme, pick));

    let (lead, trail) = if shown.split_leads {
        (split, None)
    } else {
        (None, split)
    };

    ViewHeader {
        controls: std::iter::once(tabs(shown, theme, pick))
            .chain(window)
            .chain(lead)
            .chain(filters)
            .chain(threshold)
            .chain(trail)
            .collect(),
        hint: Some(shown.status.clone()),
        keep_hint: !shown.split_leads,
        ..ViewHeader::default()
    }
}

fn tiles(shown: &ChecksScreen, theme: &Theme) -> AnyElement {
    let paint = |token: Token| rgb(theme.color(token).hex());

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S12)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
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
fn column(at: usize, columns: &[CheckHead]) -> Div {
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
                .on_press(CHECKS_SORT, move |_, window, cx| {
                    pick(ChecksPick::Column(at), window, cx);
                })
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
            .on_press(act.control(), move |_, window, cx| {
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
        .on_press(CHECKS_SELECT, move |_, window, cx| {
            select(ChecksPick::Row(id.clone()), window, cx);
        })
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
        let control = if yes {
            CHECKS_KILL_CONFIRM
        } else {
            CHECKS_KEEP
        };

        Button::new(id, label, theme).on_press(control, move |_, window, cx| {
            pick(ChecksPick::Answer(yes), window, cx);
        })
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
