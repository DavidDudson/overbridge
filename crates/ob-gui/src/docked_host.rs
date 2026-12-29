//! Shows the docked panel in the diff's place, and keeps its view read.

use gpui::{AnyElement, Context, IntoElement as _, KeyDownEvent, Window};
use jiff::Timestamp;
use ob_gui_api::Activity;
use ob_gui_views::{FetchError, ViewKey};
use ob_proto::gui::TaskStatus;

use super::{Overlay, Shell, inbox_host, panel_host};
use crate::chords::{is_toggle_inbox, is_toggle_tasks};
use crate::diff_column::{Placement, Width};
use crate::docked::{Docked, Read};
use crate::tasks_panel;
use crate::tasks_panel_view;

/// The docked panels' reads; which one is up is the column's.
#[derive(Debug, Default)]
pub(super) struct DockedReads {
    tasks: Read<TaskStatus>,
    /// The workspace last asked for, so a failed read is not asked again on every frame.
    asked: String,
    /// The panel moved with no window at hand, so the keyboard goes to what is drawn next.
    return_keys: bool,
}

/// The panel on screen. A drawer, the full diff and a diff the agent opened draw over it.
pub(super) fn shown(shell: &Shell) -> Option<Docked> {
    let ws = shell.controller.workspaces().focused()?;
    let covered = shell.overlay != Overlay::None
        || shell.over.peek.state.open(ws).is_some()
        || shell.placement(ws) == Placement::Full;

    shell.diff_column.docked.filter(|_| !covered)
}

/// Hides the panel when it is on screen, else brings it up over whatever covered its place.
pub(super) fn toggle(shell: &mut Shell, docked: Docked, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if shown(shell) == Some(docked) {
        dismiss(shell);
    } else {
        if shell.over.peek.state.open(&ws).is_some() {
            panel_host::close_panel(shell, cx);
        }
        shell.focus_turns(false);
        shell.focus_top(false);
        shell.overlay = Overlay::None;
        shell.diff_column.close_full(&ws);
        shell.diff_column.blur();
        shell.diff_column.docked = Some(docked);
        // the shell side may be covered now; a narrow window moves the keyboard itself
        shell.docked.return_keys = shell.diff_column.width() != Width::Narrow;
        read(shell, cx);
    }
    cx.notify();
}

/// The panel a window chord toggles.
pub(super) fn chord(event: &KeyDownEvent) -> Option<Docked> {
    match (is_toggle_tasks(event), is_toggle_inbox(event)) {
        (true, _) => Some(Docked::Tasks),
        (false, true) => Some(Docked::Inbox),
        (false, false) => None,
    }
}

pub(super) const fn hide(shell: &mut Shell) {
    shell.diff_column.docked = None;
}

/// Hides the panel and hands the keyboard back to what it covered.
const fn dismiss(shell: &mut Shell) {
    hide(shell);
    shell.docked.return_keys = true;
}

pub(super) fn settle_keyboard(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut shell.docked.return_keys) {
        shell.focus_pane(window, cx);
    }
}

pub(super) const fn return_keys(shell: &mut Shell) {
    shell.docked.return_keys = true;
}

fn read(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let ws = shell.controller.workspaces().focused();
    if let (Some(Docked::Tasks), Some(ws)) = (shell.diff_column.docked, ws) {
        ws.clone_into(&mut shell.docked.asked);
        let key = ViewKey::Tasks(shell.docked.asked.clone());
        shell.read_view(key, cx);
    }
}

/// Reads the view of a workspace the panel has just moved to. Changes arrive as events.
pub(super) fn follow(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let ws = shell.controller.workspaces().focused();
    if ws.is_some_and(|ws| shell.docked.asked != ws) {
        read(shell, cx);
    }
}

/// Keeps a reply for the focused workspace's panel and redraws when it changed.
pub(super) fn apply(
    shell: &mut Shell,
    key: &ViewKey,
    body: &Result<String, FetchError>,
    cx: &mut Context<'_, Shell>,
) {
    let (ViewKey::Tasks(ws) | ViewKey::Inbox(ws)) = key else {
        return;
    };
    let changed = if matches!(key, ViewKey::Inbox(_)) {
        inbox_host::apply(shell, ws, body)
    } else {
        tasks_read(shell, ws, body)
    };
    if changed {
        cx.notify();
    }
}

/// Keeps the tasks of the focused workspace while their panel is docked.
fn tasks_read(shell: &mut Shell, ws: &str, body: &Result<String, FetchError>) -> bool {
    if shell.diff_column.docked != Some(Docked::Tasks)
        || shell.controller.workspaces().focused() != Some(ws)
    {
        return false;
    }
    match parsed(body) {
        Ok(status) => shell.docked.tasks.keep(ws, status),
        Err(why) => {
            shell.report(why);
            true
        }
    }
}

pub(super) fn parsed<T: serde::de::DeserializeOwned>(
    body: &Result<String, FetchError>,
) -> Result<T, String> {
    body.as_ref()
        .map_err(ToString::to_string)
        .and_then(|text| serde_json::from_str(text).map_err(|error| format!("Bad reply: {error}")))
}

pub(super) fn element(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let docked = shown(shell)?;
    let weak = cx.weak_entity();
    let hide = move |_: &mut Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, |shell, cx| {
            dismiss(shell);
            cx.notify();
        });
    };

    Some(match docked {
        Docked::Tasks => {
            let cards = shell.controller.workspaces().cards();
            let asking = cards
                .iter()
                .any(|card| card.ws == ws && card.activity == Activity::Waiting);
            let model = tasks_panel::panel(shell.docked.tasks.of(ws), asking, Timestamp::now());

            tasks_panel_view::view(&model, &shell.theme, hide).into_any_element()
        }
        Docked::Inbox => inbox_host::element(shell, ws, hide, cx),
    })
}
