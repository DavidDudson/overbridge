//! The diff panel in the shell: gathers what `panel_host.rs` needs and carries out its effects.

use std::time::Instant;

use gpui::{AnyElement, Context, Window};
use ob_action::Action;
use ob_gui_api::Key;
use ob_gui_diff_gpui::Pick;
use ob_proto::gui::DiffPanel;

use super::panel_host::{self, At, Effect, Facts, View};
use super::{Overlay, Shell, diff_open, header_row};
use crate::diff_column::Placement;
use crate::panel::{Keyboard, TICK};

fn keyboard_elsewhere(shell: &Shell) -> bool {
    shell.tops.focused || shell.side_list_focused()
}

/// Runs `step` on the panel with the facts it reads.
fn with_panel<T>(
    shell: &mut Shell,
    step: impl FnOnce(&mut crate::panel::Panel, Facts<'_>, &ob_gui_api::Theme) -> T,
) -> T {
    let elsewhere = keyboard_elsewhere(shell);
    let facts = Facts {
        focused: shell.controller.workspaces().focused(),
        elsewhere,
    };

    step(&mut shell.diff.over.peek, facts, &shell.launched.theme)
}

fn perform(shell: &mut Shell, effects: impl IntoIterator<Item = Effect>, cx: &Context<'_, Shell>) {
    for effect in effects {
        match effect {
            Effect::Tick => start_ticking(shell, cx),
            Effect::Send { action, ws, seq } => send(shell, action, ws, seq, cx),
            Effect::Gone(ws) => {
                if shell.diff.column.read.as_deref() == Some(ws.as_str()) {
                    shell.reload_diff(ws, cx);
                }
            }
            Effect::Failed { ws, message } => shell.diff.error = Some((ws, message)),
        }
    }
}

/// True when the read changed what is on screen.
pub(super) fn read(shell: &mut Shell, ws: &str, body: &str, cx: &Context<'_, Shell>) -> bool {
    let Ok(read) = serde_json::from_str::<DiffPanel>(body) else {
        return false;
    };
    let (changed, effects) = with_panel(shell, |panel, facts, theme| {
        let now = Instant::now();
        panel_host::apply(panel, ws, &read, At { facts, theme, now })
    });
    perform(shell, effects, cx);

    changed
}

fn start_ticking(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let task = cx.spawn(async move |this, cx| {
        let mut alive = true;
        while alive {
            cx.background_executor().timer(TICK).await;
            alive = this.update(cx, on_tick).unwrap_or(false);
        }
    });
    shell.diff.over.peek.ticking = Some(task);
}

fn on_tick(shell: &mut Shell, cx: &mut Context<'_, Shell>) -> bool {
    let effect = with_panel(shell, |panel, facts, _| {
        panel_host::tick(panel, facts, Instant::now())
    });
    perform(shell, effect, cx);
    cx.notify();

    shell.diff.over.peek.state.current().is_some()
}

fn send(shell: &mut Shell, action: Action, ws: String, seq: u64, cx: &Context<'_, Shell>) {
    let pending = match shell.diff.diffs.prepare_panel(action, &ws, seq) {
        Ok(pending) => pending,
        Err(message) => return failed(shell, ws, seq, message, cx),
    };
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        if let Err(message) = sent {
            this.update(cx, |shell, cx| {
                failed(shell, ws, seq, message, cx);
                cx.notify();
            })
            .unwrap_or_default();
        }
    })
    .detach();
}

fn failed(shell: &mut Shell, ws: String, seq: u64, message: String, cx: &Context<'_, Shell>) {
    let effects = with_panel(shell, |panel, facts, theme| {
        let now = Instant::now();
        panel_host::failed(panel, ws, seq, message, At { facts, theme, now })
    });
    perform(shell, effects, cx);
}

pub(super) fn close_panel(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let effects = with_panel(shell, |panel, facts, _| panel_host::close(panel, facts));
    perform(shell, effects, cx);
}

pub(super) fn touch(shell: &mut Shell) {
    shell.diff.over.peek.state.touch(Instant::now());
}

pub(super) fn pick(shell: &mut Shell, pick: Pick, cx: &mut Context<'_, Shell>) {
    let chosen = shell.diff.over.peek.pane.as_mut().and_then(|pane| {
        pane.pick(pick);
        panel_host::copy_from(pane, cx)
    });
    if let Some(mode) = chosen {
        shell.keep_layout(mode, cx);
    }
    touch(shell);
    cx.notify();
}

pub(super) fn settle_panel_keyboard(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    match shell.diff.over.peek.keyboard.take() {
        Some(Keyboard::Take) => {
            shell.focus_top(false);
            shell.focus_turns(false);
            window.focus(&shell.window.focus, cx);
        }
        Some(Keyboard::Return) => shell.focus_pane(window, cx),
        None => {}
    }
}

fn panel_on_screen(shell: &Shell) -> Option<String> {
    let ws = shell.controller.workspaces().focused()?;
    shell
        .diff
        .over
        .peek
        .state
        .open(ws)
        .map(|open| open.ws.clone())
}

fn panel_in_column(shell: &Shell, ws: &str) -> bool {
    shell.full_diff().is_none() && shell.placement(ws) != Placement::Hidden
}

pub(super) fn panel_key(shell: &mut Shell, key: &Key, cx: &Context<'_, Shell>) -> bool {
    if shell.layers.overlay != Overlay::None {
        return false;
    }
    let Some((used, effects)) = with_panel(shell, |panel, facts, _| {
        panel_host::key(panel, key, facts, Instant::now())
    }) else {
        return false;
    };
    perform(shell, effects, cx);
    let chosen = shell
        .diff
        .over
        .peek
        .pane
        .as_mut()
        .and_then(|pane| panel_host::copy_from(pane, cx));
    if let Some(mode) = chosen {
        shell.keep_layout(mode, cx);
    }

    used
}

pub(super) fn panel_over_body(shell: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let ws = panel_on_screen(shell)?;
    if shell.layers.overlay != Overlay::None || panel_in_column(shell, &ws) {
        return None;
    }
    panel_area(shell, &ws, cx)
}

pub(super) fn panel_area(
    shell: &mut Shell,
    ws: &str,
    cx: &Context<'_, Shell>,
) -> Option<AnyElement> {
    let open = shell.diff.over.peek.state.open(ws)?.clone();
    let narrow = panel_in_column(shell, ws);
    let picked = shell.picked_layout();
    let shared = shell.diff.header.prefs;
    let chosen = shell.diff.over.peek.pane.as_mut()?.sync_prefs(shared);
    if let Some(chosen) = chosen {
        shell.diff.header.prefs = chosen;
        shell.save_layout(cx);
    }
    let on_pick = panel_host::on_pick(cx);
    let menu = diff_open::row_menu("diff-panel-menu", &shell.launched.theme, &on_pick);
    let body = panel_host::body(&mut shell.diff.over.peek, narrow, picked, (&on_pick, &menu))?;
    let drawn: &Shell = shell;

    let view = View {
        open: &open,
        theme: &drawn.launched.theme,
        width: drawn.diff_width(ws),
    };

    Some(panel_host::area(
        &drawn.diff.over.peek,
        &view,
        body,
        |entries| header_row::more(drawn, "diff-peek", entries, cx),
        cx,
    ))
}
