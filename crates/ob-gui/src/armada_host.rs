//! The Armada screen's window glue.

use crate::armada_screen::{self, ArmadaInput, Hands};
use crate::daemon::Daemon;
use crate::screens::Screen;
use crate::tabs::Tab;
use crate::work_graph::{GraphInput, OnInput};
use gpui::{AnyElement, Context, Window};
use ob_gui_views::{ArmadaPanels, Goto};
use std::rc::Rc;

use super::{Shell, header_row};
use ob_gui_api::metrics::size;

pub(super) fn area(this: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let shell = cx.entity().downgrade();
    let on: armada_screen::OnArmada = Rc::new(move |input, window, cx| {
        shell
            .update(cx, |shell, cx| on_armada(shell, input, window, cx))
            .unwrap_or_default();
    });
    let down = this.daemon.as_ref().is_none_or(Daemon::is_down);

    let inset = f32::from(size::STEP_NAME);
    let draw = |header| header_row::draw(this, "armada", header, inset, cx);
    let input = graph_sender(cx);

    armada_screen::screen(
        this.tabs.armada_shown(),
        down,
        &this.theme,
        &Hands {
            input: &input,
            on: &on,
            draw: &draw,
        },
    )
}

/// Steps and checks move under a summary without its armada changing.
pub(super) fn reread(this: &Shell, cx: &Context<'_, Shell>) {
    if this.open_tab() == Some(Tab::Armada)
        && let Some(key) = this.tabs.armada_shown().summary_key()
    {
        this.read_view(key, cx);
    }
}

fn read_unread(this: &Shell, cx: &Context<'_, Shell>) {
    if let Some(key) = this.tabs.armada_shown().unread_summary() {
        this.read_view(key, cx);
    }
}

/// A click on a sidebar head shows that armada; on one already shown and open it folds it.
pub(super) fn pick(this: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let shown =
        this.open_tab() == Some(Tab::Armada) && this.tabs.armada_shown().selected() == Some(name);
    if shown || !this.controller.armada_open(name) {
        this.controller.toggle_armada(name);
    }
    this.tabs.armada().select(name);
    this.show(Screen::Armada, window, cx);
    read_unread(this, cx);
    cx.notify();
}

/// A drag is saved when it ends, so only a press saves here.
fn keep_panels(this: &mut Shell, panels: ArmadaPanels, cx: &Context<'_, Shell>) {
    this.tabs.armada().set_panels(panels);
    this.save_layout(cx);
}

fn on_armada(
    this: &mut Shell,
    input: ArmadaInput,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let toggled = matches!(input, ArmadaInput::ToggleSummary);
    let pane = this.tabs.armada();
    let panels = pane.panels();
    match input {
        ArmadaInput::Select(name) => pane.select(&name),
        ArmadaInput::TogglePause => pane.toggle_pause(),
        ArmadaInput::Retry(item) => pane.retry(&item),
        ArmadaInput::Focus(item) => pane.focus(&item),
        ArmadaInput::ClearFocus => pane.clear_focus(),
        ArmadaInput::Reprioritise(by) => pane.reprioritise(by),
        ArmadaInput::Item(index) => pane.open_item(index),
        ArmadaInput::Url(url) => pane.open(Goto::Url(url)),
        ArmadaInput::ToggleDone => pane.toggle_done(),
        ArmadaInput::Orchestrator => this.show(Screen::Orchestrator, window, cx),
        ArmadaInput::ToggleSummary => pane.toggle_summary(),
        ArmadaInput::Row(index) => pane.open_row(index),
        ArmadaInput::Resize(share) => pane.resize_panels(share),
        ArmadaInput::Fold(panel) => keep_panels(this, panels.toggled_fold(panel), cx),
        ArmadaInput::Maximise(panel) => keep_panels(this, panels.toggled_maximise(panel), cx),
        ArmadaInput::EvenPanels => keep_panels(this, panels.evened(), cx),
    }
    // a summary read before stays cached, so showing it again reads it anew
    if toggled {
        reread(this, cx);
    } else {
        read_unread(this, cx);
    }
    if let Some((from, call)) = this.tabs.take_call() {
        this.post_tab_call(from, call, cx);
    }
    if let Some(goto) = this.tabs.take_open() {
        this.follow(goto, window, cx);
    }
    cx.notify();
}

fn graph_sender(cx: &Context<'_, Shell>) -> OnInput {
    let shell = cx.entity().downgrade();

    Rc::new(move |input, window, cx| {
        let _gone = shell.update(cx, |shell, cx| on_graph(shell, input, window, cx));
    })
}

fn on_graph(this: &mut Shell, input: GraphInput, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let redraw = graph_input(this, input);
    if let Some(goto) = this.tabs.take_open() {
        this.follow(goto, window, cx);
    }
    if redraw {
        cx.notify();
    }
}

fn graph_input(this: &mut Shell, input: GraphInput) -> bool {
    let pane = this.tabs.armada();
    match input {
        GraphInput::Measured(size) => {
            return pane.graph().is_some_and(|graph| {
                pane.graph_view_mut()
                    .settle(size, (graph.width, graph.height), None)
            });
        }
        GraphInput::Pick(index) => {
            if pane.graph_view().dragged() {
                return false;
            }
            pane.open_item(index);
        }
        GraphInput::Press(at) => {
            pane.graph_view_mut().press(at);
            return false;
        }
        GraphInput::Drag(at) => return pane.graph_view_mut().drag(at),
        GraphInput::Release => {
            pane.graph_view_mut().release();
            return false;
        }
        GraphInput::Pan(by) => pane.graph_view_mut().move_by(by.0, by.1),
        GraphInput::Zoom(factor, at) => pane.graph_view_mut().zoom_at(factor, at),
        GraphInput::Fit => pane.graph_view_mut().ask_fit(),
    }

    true
}
