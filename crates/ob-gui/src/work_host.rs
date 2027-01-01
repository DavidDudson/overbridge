//! The Work screen's window glue: the board and its graph, its filter and the level mapping.

use crate::actions::DOWN;
use crate::controls::button::{Button, Variant};
use crate::controls::view_header::{Control, OnPress, button_width};
use crate::daemon::Daemon;
use crate::lines_view;
use crate::lucide::Lucide;
use crate::matches_panel::{LevelsPress, LevelsView, matches_panel};
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::status_bar::{self, Server};
use crate::tabs::Tab;
use crate::work_bar::{
    blocked_toggle, group_switch, level_switch, scope_switch, view_switch, work_bar,
};
use crate::work_detail::{PanelActions, work_detail};
use crate::work_graph::{GraphInput, OnInput, controls, work_graph};
use crate::work_held::work_held;
use crate::work_kanban::{CardAct, KanbanScroll, OnCard, work_kanban};
use crate::work_picks::{LoopActions, PickActions, work_picks};
use crate::work_table::{Clicks, work_table};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ScrollHandle, Window, div,
};
use gpui::{Focusable as _, InteractiveElement as _, ParentElement as _, Styled as _};
use gpui_component::input::{InputEvent, InputState};
use ob_gui_api::control_ids::{
    WORK_INITIATIVE, WORK_INITIATIVE_MENU, WORK_MATCHES, WORK_PROJECT, WORK_PROJECT_MENU,
};
use ob_gui_api::metrics::size;
use ob_gui_views::{Grouping, GuessLine, LEVEL_FIELDS, LevelField, WorkView, WorklistScope};
use ob_proto::gui::LevelMapping;
use std::rc::Rc;

use super::{BOARDS_READ_LIMIT, Overlay, Shell, header_row, ticket_host};
use crate::workspace_list::ListState;

/// What the Work screen keeps outside its pane.
pub(super) struct WorkHost {
    pub(super) filter: Entity<InputState>,
    /// The level mapping's fields while it is being edited.
    pub(super) levels_fields: Option<Vec<Entity<InputState>>>,
    pub(super) scroll: ScrollHandle,
    kanban: KanbanScroll,
    pub(super) ticket: ticket_host::TicketHost,
}

impl WorkHost {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, Shell>) -> Self {
        Self {
            filter: work_filter_field(window, cx),
            levels_fields: None,
            scroll: ScrollHandle::new(),
            kanban: KanbanScroll::default(),
            ticket: ticket_host::TicketHost::default(),
        }
    }
}

/// A saved level mapping closes its fields; the boards apply it only when they are read again.
/// A failed save keeps what was typed.
pub(super) fn reread_mapped(this: &mut Shell, saved: bool, cx: &Context<'_, Shell>) {
    if saved {
        this.work.levels_fields = None;
        refresh_worklist(this, true, cx);
    }
}

fn start_ticket(this: &mut Shell, repo: &str, cx: &mut Context<'_, Shell>) {
    this.tabs.work().start_in(repo);
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    cx.notify();
}

fn start_pick(this: &mut Shell, key: &str, repo: &str, cx: &mut Context<'_, Shell>) {
    this.tabs.work().start_pick(key, repo);
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    cx.notify();
}

fn refresh_worklist(this: &mut Shell, force: bool, cx: &Context<'_, Shell>) {
    let scope = this.tabs.work().chosen_scope();
    let daemon = this.reach.daemon.clone().filter(|_| !this.link.down());
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { post_refresh(daemon.as_ref(), scope, force) })
            .await;
        this.update(cx, |shell, cx| {
            shell.tabs.posted(Tab::Work, result.map(|()| String::new()));
            shell.read_tab(Tab::Work, cx);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

pub(super) fn area(
    this: &mut Shell,
    detail_width: Option<f32>,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let now = i64::try_from(status_bar::epoch_ms()).unwrap_or_default();
    this.tabs.work().set_now(now);
    this.tabs
        .work()
        .set_needs_you(this.controller.needs_you().clone());
    let unread = match this.link.list {
        ListState::Loading => Some("Loading workspaces…"),
        ListState::Failed(_) => Some("Workspaces unavailable."),
        ListState::Ready => None,
    };
    this.tabs
        .work()
        .set_held(this.controller.workspaces().cards(), unread);
    let view = this.tabs.work().work_view();
    let table = match view {
        WorkView::List => work_rows(this, cx),
        WorkView::Graph => work_graph_area(this, cx),
        WorkView::Kanban => work_kanban_area(this, cx),
        WorkView::Held => work_held_area(this, cx),
    };
    // the picks and the panel are about tickets
    let tickets = view != WorkView::Held;
    let picks = tickets.then(|| work_picks_area(this, cx)).flatten();
    let shell = cx.entity().downgrade();
    let side = tickets
        .then(|| work_panel(this, detail_width, cx))
        .flatten();
    // a window too narrow for both shows the panel in the list's place
    let (table, panel) = match (detail_width, side) {
        (None, Some(side)) => (side, None),
        (_, side) => (table, side),
    };
    let switches = work_switches(this, cx);
    let header = work_bar(
        tickets.then(|| this.tabs.work().chips()),
        &this.work.filter,
        &this.launched.theme,
        switches,
        move |chip, _, cx| {
            shell
                .update(cx, |shell, cx| {
                    shell.tabs.work().toggle(chip);
                    cx.notify();
                })
                .unwrap_or_default();
        },
    );
    let bar = header_row::draw(this, "work", header, 0.0, cx);
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(bar)
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .children(picks)
                        .child(div().flex_1().min_h_0().child(table)),
                )
                .children(panel),
        )
        .into_any_element()
}

/// Drawn whether or not a workspace is focused.
pub(super) fn work_rows(this: &mut Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let shell = cx.entity().downgrade();
    let sorter = shell.clone();
    let selector = shell.clone();
    let folder = shell;
    work_table(
        &this.tabs.work().table(),
        &this.launched.theme,
        &this.work.scroll,
        Clicks {
            sort: move |column, _: &mut Window, cx: &mut App| {
                sorter
                    .update(cx, |shell, cx| {
                        shell.tabs.work().sort_by(column);
                        shell
                            .work
                            .scroll
                            .scroll_to_item(shell.tabs.work().scroll_row());
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
            fold: move |epic: &str, _: &mut Window, cx: &mut App| {
                folder
                    .update(cx, |shell, cx| {
                        shell.tabs.work().fold(epic);
                        shell
                            .work
                            .scroll
                            .scroll_to_item(shell.tabs.work().scroll_row());
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
            select: move |index, _: &mut Window, cx: &mut App| {
                selector
                    .update(cx, |shell, cx| {
                        shell.tabs.work().select(index);
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
        },
    )
}

fn work_held_area(this: &mut Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let shell = cx.entity().downgrade();

    work_held(
        &this.tabs.work().held(),
        &this.launched.theme,
        &this.work.scroll,
        move |ws, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.tabs.work().thaw(ws);
                post_work_call(shell, cx);
            });
        },
    )
}

fn work_kanban_area(this: &mut Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let shell = cx.entity().downgrade();
    let on: OnCard = Rc::new(move |key, act, window, cx| {
        let _gone = shell.update(cx, |shell, cx| on_card(shell, key, act, window, cx));
    });
    let board = this.tabs.work().kanban();
    this.work.kanban.follow(&board);
    let server = if this.link.down() {
        Server::Disconnected
    } else {
        Server::Connected
    };

    work_kanban(&board, &this.launched.theme, &this.work.kanban, server, &on)
}

fn on_card(
    this: &mut Shell,
    key: &str,
    act: CardAct,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let pane = this.tabs.work();
    match act {
        CardAct::Select => {
            pane.select_card(key);
        }
        CardAct::Open => pane.open_card(key),
        CardAct::Start => pane.start_card(key),
        CardAct::Silence => pane.silence_card(key),
    }
    post_work_call(this, cx);
    if let Some(goto) = this.tabs.take_open() {
        this.follow(goto, window, cx);
    }
}

fn graph_sender(cx: &Context<'_, Shell>) -> OnInput {
    let shell = cx.entity().downgrade();

    Rc::new(move |input, _, cx| {
        let _gone = shell.update(cx, |shell, cx| on_graph(shell, input, cx));
    })
}

fn work_switches(this: &mut Shell, cx: &Context<'_, Shell>) -> Vec<Control> {
    let viewer = cx.entity().downgrade();
    let grouper = viewer.clone();
    let chosen_view = this.tabs.work().work_view();
    let scoper = viewer.clone();
    let scope = scope_switch(
        this.tabs.work().scope(),
        &this.launched.theme,
        move |scope, _, cx| {
            let _gone = scoper.update(cx, |shell, cx| show_scope(shell, scope, cx));
        },
    );
    let project = project_picker(this, cx);
    let view = view_switch(chosen_view, &this.launched.theme, move |view, _, cx| {
        let _gone = viewer.update(cx, |shell, cx| {
            shell.tabs.work().show(view);
            shell
                .work
                .scroll
                .scroll_to_item(shell.tabs.work().scroll_row());
            cx.notify();
        });
    });
    if chosen_view == WorkView::Held {
        return vec![view];
    }
    let shown = if chosen_view == WorkView::Graph {
        let epic_level = this.tabs.work().epic_level();
        let level = work_level(this, epic_level, cx);
        let initiative = epic_level.then(|| initiative_picker(this, cx)).flatten();
        let view = *this.tabs.work().graph_view();
        let input = graph_sender(cx);
        let zoom = controls(&this.launched.theme, &view, &input);
        [Some(level), initiative, Some(zoom)]
    } else {
        // a board has its own columns, so nothing groups it
        let grouping = (chosen_view == WorkView::List).then(|| {
            let chosen = this.tabs.work().grouping();
            group_switch(chosen, &this.launched.theme, move |grouping, _, cx| {
                let _gone = grouper.update(cx, |shell, cx| group_work(shell, grouping, cx));
            })
        });
        [grouping, Some(show_blocked_button(this, cx)), None]
    };

    [Some(scope), project, Some(view)]
        .into_iter()
        .chain(shown)
        .chain([Some(matches_button(this, cx))])
        .flatten()
        .collect()
}

fn show_blocked_button(this: &mut Shell, cx: &Context<'_, Shell>) -> Control {
    let shell = cx.entity().downgrade();
    let show = this.tabs.work().shows_blocked();

    blocked_toggle(show, &this.launched.theme, move |show, _, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            shell.tabs.work().set_show_blocked(show);
            cx.notify();
        });
    })
}

fn matches_button(this: &mut Shell, cx: &Context<'_, Shell>) -> Control {
    let count = this.tabs.work().guesses_to_check();
    let label = if count == 0 {
        "Levels and matches".to_owned()
    } else {
        format!("Levels and matches, {count} to check")
    };
    let shell = cx.entity().downgrade();
    let toggle: OnPress = Rc::new(move |_, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            shell.tabs.work().toggle_matches();
            cx.notify();
        });
    });

    Control::button(
        ("work-matches-toggle", WORK_MATCHES),
        label,
        None,
        &this.launched.theme,
        &toggle,
    )
}

fn work_level(this: &Shell, epic_level: bool, cx: &Context<'_, Shell>) -> Control {
    let shell = cx.entity().downgrade();

    level_switch(
        epic_level,
        &this.launched.theme,
        move |epic_level, _, cx| {
            let _gone = shell.update(cx, |shell, cx| show_level(shell, epic_level, cx));
        },
    )
}

fn show_level(this: &mut Shell, epic_level: bool, cx: &mut Context<'_, Shell>) {
    this.tabs.work().set_epic_level(epic_level);
    cx.notify();
}

fn show_initiative(this: &mut Shell, initiative: Option<String>, cx: &mut Context<'_, Shell>) {
    this.tabs.work().set_initiative(initiative);
    cx.notify();
}

fn initiative_picker(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<Control> {
    let all = this.tabs.work().initiatives();
    if all.is_empty() {
        return None;
    }
    let chosen = this.tabs.work().initiative().map(str::to_owned);
    let label = all
        .iter()
        .find(|(key, _)| Some(key) == chosen.as_ref())
        .map_or_else(
            || format!("All initiatives {}", all.len()),
            |(_, title)| title.clone(),
        );
    let width = button_width(&label) + f32::from(size::ICON);
    let entries = initiative_entries(this, cx);
    let shell = cx.entity().downgrade();
    let button = Button::new("work-initiative", label, &this.launched.theme)
        .variant(Variant::Secondary)
        .icon(Lucide::ChevronDown)
        .on_press(WORK_INITIATIVE_MENU, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| click_initiatives(shell, window, cx));
        });
    let pressed = cx.weak_entity();

    let inline = div()
        .flex()
        .flex_col()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.tabs.initiative_menu.was_open = shell.tabs.initiative_menu.open.is_some();
            });
        })
        .child(button)
        .children(
            this.tabs
                .initiative_menu
                .open
                .as_ref()
                .map(|menu| menu.hanging(&this.launched.theme)),
        )
        .into_any_element();

    Some(Control {
        width,
        inline,
        entries,
    })
}

fn show_scope(this: &mut Shell, scope: WorklistScope, cx: &mut Context<'_, Shell>) {
    if this.tabs.work().choose_scope(scope) {
        refresh_worklist(this, false, cx);
        cx.notify();
    }
}

fn show_project(this: &mut Shell, project: Option<String>, cx: &mut Context<'_, Shell>) {
    this.tabs.work().choose_project(project);
    cx.notify();
}

fn project_picker(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<Control> {
    let chosen = this.tabs.work().project().map(str::to_owned);
    if chosen.is_none() && this.tabs.work().projects().len() < 2 {
        return None;
    }
    let label = chosen.unwrap_or_else(|| "All projects".to_owned());
    let width = button_width(&label) + f32::from(size::ICON);
    let entries = project_entries(this, cx);
    let shell = cx.entity().downgrade();
    let button = Button::new("work-project", label, &this.launched.theme)
        .variant(Variant::Secondary)
        .icon(Lucide::ChevronDown)
        .on_press(WORK_PROJECT_MENU, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| click_projects(shell, window, cx));
        });
    let pressed = cx.weak_entity();

    let inline = div()
        .flex()
        .flex_col()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.tabs.project_menu.was_open = shell.tabs.project_menu.open.is_some();
            });
        })
        .child(button)
        .children(
            this.tabs
                .project_menu
                .open
                .as_ref()
                .map(|menu| menu.hanging(&this.launched.theme)),
        )
        .into_any_element();

    Some(Control {
        width,
        inline,
        entries,
    })
}

fn project_entries(this: &mut Shell, cx: &Context<'_, Shell>) -> Vec<Entry> {
    let shell = cx.entity().downgrade();
    let entry = |label: String, project: Option<String>| {
        let shell = shell.clone();
        Entry::Item(Item::new(label).on_press(WORK_PROJECT, move |_, cx| {
            let _gone = shell.update(cx, |shell, cx| show_project(shell, project.clone(), cx));
        }))
    };

    std::iter::once(entry("All projects".to_owned(), None))
        .chain(
            this.tabs
                .work()
                .projects()
                .into_iter()
                .map(|project| entry(project.clone(), Some(project))),
        )
        .collect()
}

fn click_projects(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut this.tabs.project_menu.was_open) {
        return;
    }
    let entries = project_entries(this, cx);
    let menu = Dropped::open(&entries, &this.launched.theme, window, cx, |shell, cx| {
        shell.tabs.project_menu.open = None;
        cx.notify();
    });
    this.tabs.project_menu.open = Some(menu);
    cx.notify();
}

fn initiative_entries(this: &mut Shell, cx: &Context<'_, Shell>) -> Vec<Entry> {
    let shell = cx.entity().downgrade();
    let entry = |label: String, key: Option<String>| {
        let shell = shell.clone();
        Entry::Item(Item::new(label).on_press(WORK_INITIATIVE, move |_, cx| {
            let _gone = shell.update(cx, |shell, cx| show_initiative(shell, key.clone(), cx));
        }))
    };

    std::iter::once(entry("All initiatives".to_owned(), None))
        .chain(
            this.tabs
                .work()
                .initiatives()
                .into_iter()
                .map(|(key, title)| entry(title, Some(key))),
        )
        .collect()
}

fn click_initiatives(this: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut this.tabs.initiative_menu.was_open) {
        return;
    }
    let entries = initiative_entries(this, cx);
    let menu = Dropped::open(&entries, &this.launched.theme, window, cx, |shell, cx| {
        shell.tabs.initiative_menu.open = None;
        cx.notify();
    });
    this.tabs.initiative_menu.open = Some(menu);
    cx.notify();
}

pub(super) fn work_graph_area(this: &mut Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let Some(graph) = this.tabs.work().graph() else {
        return work_rows(this, cx);
    };
    let input = graph_sender(cx);

    let view = *this.tabs.work().graph_view();
    let table = this.tabs.work().table();

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(lines_view::listed(&table.above, &this.launched.theme))
        .child(div().flex_1().min_h_0().child(work_graph(
            graph,
            view,
            &this.launched.theme,
            &input,
            &ob_gui_views::EdgeKind::ALL,
        )))
        .child(lines_view::listed(&table.below, &this.launched.theme))
        .into_any_element()
}

fn on_graph(this: &mut Shell, input: GraphInput, cx: &mut Context<'_, Shell>) {
    if graph_input(this, input) {
        cx.notify();
    }
}

fn group_work(this: &mut Shell, grouping: Grouping, cx: &mut Context<'_, Shell>) {
    this.tabs.work().set_grouping(grouping);
    this.work
        .scroll
        .scroll_to_item(this.tabs.work().scroll_row());
    cx.notify();
}

fn graph_input(this: &mut Shell, input: GraphInput) -> bool {
    let work = this.tabs.work();
    match input {
        GraphInput::Measured(size) => {
            let Some(graph) = work.graph() else {
                return false;
            };
            let selected = graph
                .nodes
                .iter()
                .find(|node| node.selected)
                .map(|node| ((node.left, node.top), graph.node));

            return work
                .graph_view_mut()
                .settle(size, (graph.width, graph.height), selected);
        }
        GraphInput::Press(at) => {
            work.graph_view_mut().press(at);
            return false;
        }
        GraphInput::Drag(at) => return work.graph_view_mut().drag(at),
        GraphInput::Release => {
            work.graph_view_mut().release();
            return false;
        }
        GraphInput::Pan(by) => work.graph_view_mut().move_by(by.0, by.1),
        GraphInput::Zoom(factor, at) => work.graph_view_mut().zoom_at(factor, at),
        GraphInput::Fit => work.graph_view_mut().ask_fit(),
        GraphInput::Pick(index) => {
            if work.graph_view().dragged() {
                return false;
            }
            work.pick_node(index);
        }
    }

    true
}

pub(super) fn work_picks_area(this: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let picks = this.tabs.work().picks()?;
    let opener = cx.entity().downgrade();
    let starter = opener.clone();

    let chooser = opener.clone();
    let looper = opener.clone();
    let stopper = opener.clone();

    Some(work_picks(
        picks,
        &this.launched.theme,
        PickActions {
            loops: LoopActions {
                at_once: move |at_once: u32, _: &mut Window, cx: &mut App| {
                    let _gone = chooser.update(cx, |shell, cx| {
                        shell.tabs.work().choose_at_once(at_once);
                        cx.notify();
                    });
                },
                loop_all: move |_: &mut Window, cx: &mut App| {
                    let _gone = looper.update(cx, |shell, cx| {
                        shell.tabs.work().loop_all();
                        post_work_call(shell, cx);
                    });
                },
                stop: move |_: &mut Window, cx: &mut App| {
                    let _gone = stopper.update(cx, |shell, cx| {
                        shell.tabs.work().stop_loop();
                        post_work_call(shell, cx);
                    });
                },
            },
            open: move |key: &str, _: &mut Window, cx: &mut App| {
                opener
                    .update(cx, |shell, cx| {
                        shell.tabs.work().select_key(key);
                        shell
                            .work
                            .scroll
                            .scroll_to_item(shell.tabs.work().scroll_row());
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
            start: move |key: &str, repo: &str, _: &mut Window, cx: &mut App| {
                let _gone = starter.update(cx, |shell, cx| start_pick(shell, key, repo, cx));
            },
        },
    ))
}

fn post_work_call(this: &mut Shell, cx: &mut Context<'_, Shell>) {
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    cx.notify();
}

fn answer_guess(this: &mut Shell, guess: &GuessLine, link: bool, cx: &mut Context<'_, Shell>) {
    this.tabs.work().answer_guess(guess, link);
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    cx.notify();
}

pub(super) fn press_levels(
    this: &mut Shell,
    press: LevelsPress,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    match press {
        LevelsPress::Change => {
            let mapping = this.tabs.work().levels();
            let fields: Vec<_> = LEVEL_FIELDS
                .iter()
                .map(|field| level_field(field, &mapping, window, cx))
                .collect();
            if let Some(first) = fields.first() {
                window.focus(&first.focus_handle(cx), cx);
            }
            this.work.levels_fields = Some(fields);
        }
        LevelsPress::Save => {
            let texts: Vec<String> = this
                .work
                .levels_fields
                .iter()
                .flatten()
                .map(|field| field.read(cx).value().to_string())
                .collect();
            if !texts.is_empty() {
                this.tabs.work().save_levels(&texts);
            }
            if let Some((from, call)) = this.tabs.take_call() {
                this.post_tab_call(from, call, cx);
            }
            window.focus(&this.window.focus, cx);
        }
        LevelsPress::Cancel => {
            this.work.levels_fields = None;
            window.focus(&this.window.focus, cx);
        }
    }
    cx.notify();
}

/// Escape cancels an open edit, also after a failed save left no field focused.
pub(super) fn leave_levels(
    this: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let editing = this.layers.overlay == Overlay::Tab(Tab::Work)
        && this.work.levels_fields.is_some()
        && this.tabs.work().matches().is_some();
    if !editing || keystroke.key != "escape" {
        return false;
    }
    press_levels(this, LevelsPress::Cancel, window, cx);

    true
}

pub(super) fn work_panel(
    this: &mut Shell,
    width: Option<f32>,
    cx: &Context<'_, Shell>,
) -> Option<AnyElement> {
    if let Some(matches) = this.tabs.work().matches() {
        let answering = cx.entity().downgrade();
        let pressing = cx.entity().downgrade();

        return Some(matches_panel(
            matches,
            width,
            &this.launched.theme,
            &LevelsView {
                editing: this.work.levels_fields.as_deref(),
                press: Rc::new(move |press, window, cx| {
                    let _gone =
                        pressing.update(cx, |shell, cx| press_levels(shell, press, window, cx));
                }),
            },
            move |guess, link, _, cx| {
                let _gone = answering.update(cx, |shell, cx| answer_guess(shell, guess, link, cx));
            },
        ));
    }
    this.work.levels_fields = None;
    let width = width?;
    let detail = this.tabs.work().detail()?;
    let jumper = cx.entity().downgrade();
    let starter = jumper.clone();
    let reader = jumper.clone();

    Some(work_detail(
        detail,
        width,
        &this.launched.theme,
        PanelActions {
            open: |link: &str, _: &mut Window, cx: &mut App| {
                cx.open_url(link);
            },
            start: move |repo: &str, _: &mut Window, cx: &mut App| {
                let _gone = starter.update(cx, |shell, cx| start_ticket(shell, repo, cx));
            },
            read: move |_: &str, window: &mut Window, cx: &mut App| {
                reader
                    .update(cx, |shell, cx| {
                        shell.tabs.work().ask_reader();
                        if let Some(reader) = shell.tabs.work().take_reader() {
                            ticket_host::open(shell, reader, window, cx);
                        }
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
            jump: move |key: &str, _: &mut Window, cx: &mut App| {
                jumper
                    .update(cx, |shell, cx| {
                        shell.tabs.work().select_key(key);
                        shell
                            .work
                            .scroll
                            .scroll_to_item(shell.tabs.work().scroll_row());
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
        },
    ))
}

pub(super) fn work_filter_field(
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> Entity<InputState> {
    let field = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tickets"));
    cx.subscribe_in(
        &field,
        window,
        |shell, field, event, window, cx| match event {
            InputEvent::Change => {
                let text = field.read(cx).value();
                shell.tabs.work().set_filter(&text);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => window.focus(&shell.window.focus, cx),
            InputEvent::Focus | InputEvent::Blur => {}
        },
    )
    .detach();

    field
}

pub(super) fn leave_work_filter(
    this: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let typing = this.layers.overlay == Overlay::Tab(Tab::Work)
        && this.work.filter.focus_handle(cx).is_focused(window);
    if !typing || keystroke.key != "escape" {
        return false;
    }
    this.work
        .filter
        .update(cx, |field, cx| field.set_value("", window, cx));
    this.tabs.work().set_filter("");
    window.focus(&this.window.focus, cx);
    cx.notify();

    true
}

pub(super) fn after_work(
    this: &mut Shell,
    consumed: bool,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    if let Some(reader) = this.tabs.work().take_reader() {
        ticket_host::open(this, reader, window, cx);
    }
    if consumed {
        this.work
            .scroll
            .scroll_to_item(this.tabs.work().scroll_row());
        if this.tabs.work().take_refresh() {
            refresh_worklist(this, true, cx);
        }
    }
    if this.tabs.work().take_filter_focus() {
        let field = this.work.filter.focus_handle(cx);
        window.focus(&field, cx);
    }
}

fn refresh_path(scope: Option<WorklistScope>, force: bool) -> String {
    let query: Vec<String> = force
        .then(|| "force=1".to_owned())
        .into_iter()
        .chain(scope.map(|scope| format!("scope={}", scope.as_str())))
        .collect();

    format!("/refresh/worklist?{}", query.join("&"))
}

pub(super) fn post_refresh(
    daemon: Option<&Daemon>,
    scope: Option<WorklistScope>,
    force: bool,
) -> Result<(), String> {
    let daemon = daemon.ok_or_else(|| DOWN.to_owned())?;

    daemon
        .within(BOARDS_READ_LIMIT)
        .post(&refresh_path(scope, force))
        .map_err(|error| format!("Refresh: {error}"))
}

fn level_field(
    field: &LevelField,
    mapping: &LevelMapping,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> Entity<InputState> {
    let text = field.text(mapping);

    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(field.built_in)
            .default_value(text)
    })
}
