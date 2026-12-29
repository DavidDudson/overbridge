//! Shows the docked panel in the diff's place, and keeps its view read.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement as _, KeyDownEvent, Window};
use jiff::Timestamp;
use ob_gui_api::{Activity, Folds};
use ob_gui_views::inbox_retry_call;
use ob_gui_views::{FetchError, ViewKey};
use ob_proto::gui::{Inbox, TaskStatus, TopMenuPrAct};

use super::{Overlay, Shell, header_host, more_host, panel_host};
use crate::chords::{is_toggle_inbox, is_toggle_tasks};
use crate::ci_view::{self, OnFold, OnOpen};
use crate::diff_column::{Placement, Width};
use crate::docked::{Docked, Read};
use crate::inbox_panel;
use crate::inbox_panel_view::{self, Foot, OnAgain, OnRow, Presses};
use crate::more_menu::More;
use crate::status_bar;
use crate::tasks_panel;
use crate::tasks_panel_view;

/// The docked panels' reads; which one is up is the column's.
#[derive(Debug, Default)]
pub(super) struct DockedReads {
    tasks: Read<TaskStatus>,
    inbox: Read<Inbox>,
    /// The CI workflows opened or closed by hand.
    folds: Folds,
    /// The inbox rows opened or closed by hand, for the workspace asked.
    chosen: BTreeMap<String, bool>,
    /// The workspace last asked for, so a failed read is not asked again on every frame.
    asked: String,
    /// The panel moved with no window at hand, so the keyboard goes to what is drawn next.
    return_keys: bool,
}

#[cfg(test)]
impl DockedReads {
    /// Whether the user left an inbox row open or closed.
    pub(super) fn opened(&self, id: &str) -> Option<bool> {
        self.chosen.get(id).copied()
    }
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

/// Brings the panel up, leaving one already on screen where it is.
pub(super) fn show(shell: &mut Shell, docked: Docked, cx: &mut Context<'_, Shell>) {
    if shown(shell) != Some(docked) {
        toggle(shell, docked, cx);
    }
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

fn read(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let ws = shell.controller.workspaces().focused();
    if let (Some(docked), Some(ws)) = (shell.diff_column.docked, ws) {
        if shell.docked.asked != ws {
            shell.docked.chosen.clear();
        }
        ws.clone_into(&mut shell.docked.asked);
        let ws = shell.docked.asked.clone();
        let key = match docked {
            Docked::Tasks => Some(ViewKey::Tasks(ws)),
            Docked::Inbox => Some(ViewKey::Inbox(ws)),
            // drawn from the PR header's own read
            Docked::Ci => None,
        };
        if let Some(key) = key {
            shell.read_view(key, cx);
        }
        // the menu says whether the PR is watched
        if docked == Docked::Inbox {
            more_host::read_menu(shell, &shell.docked.asked, cx);
        }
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
    let docked = if matches!(key, ViewKey::Inbox(_)) {
        Docked::Inbox
    } else {
        Docked::Tasks
    };
    if shell.diff_column.docked != Some(docked)
        || shell.controller.workspaces().focused() != Some(ws.as_str())
    {
        return;
    }
    let kept = match docked {
        Docked::Tasks => parsed(body).map(|status| shell.docked.tasks.keep(ws, status)),
        Docked::Inbox => parsed(body).map(|inbox| shell.docked.inbox.keep(ws, inbox)),
        Docked::Ci => return,
    };
    let changed = kept.unwrap_or_else(|why| {
        shell.report(why);
        true
    });
    if changed {
        cx.notify();
    }
}

fn parsed<T: serde::de::DeserializeOwned>(body: &Result<String, FetchError>) -> Result<T, String> {
    body.as_ref()
        .map_err(ToString::to_string)
        .and_then(|text| serde_json::from_str(text).map_err(|error| format!("Bad reply: {error}")))
}

fn again(ws: &str, cx: &Context<'_, Shell>) -> OnAgain {
    let weak = cx.weak_entity();
    let asked = ws.to_owned();

    Rc::new(move |id, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            if let Err(why) = shell.actions.post(&inbox_retry_call(&asked, id)) {
                shell.report(why);
            }
            cx.notify();
        });
    })
}

fn inbox(
    shell: &Shell,
    ws: &str,
    hide: impl Fn(&mut Window, &mut gpui::App) + 'static,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let read = shell.docked.inbox.of(ws);
    let model = inbox_panel::panel(read, &shell.docked.chosen, Timestamp::now());
    let weak = cx.weak_entity();
    let on_row: OnRow = Rc::new(move |id, open, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.docked.chosen.insert(id.to_owned(), !open);
            cx.notify();
        });
    });

    let menu = shell.more.top_menu.as_ref().filter(|(read, _)| read == ws);
    let header = shell
        .top
        .as_ref()
        .is_some_and(|top| top.host.loaded())
        .then(|| header_host::header(shell));
    let line = inbox_panel::watch_line(header.as_ref(), menu.map(|(_, menu)| menu));
    let watch = More::Pr(TopMenuPrAct::Watch);
    let entry = more_host::more_rows(shell, ws)
        .into_iter()
        .find(|row| row.what == watch);
    let weak = cx.weak_entity();
    let asked = ws.to_owned();
    let on_watch = move |window: &mut Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, |shell, cx| {
            more_host::more_action(shell, &asked, &watch, window, cx);
            cx.notify();
        });
    };

    let foot = Foot {
        line,
        entry,
        on_press: Box::new(on_watch),
    };

    let presses = Presses {
        row: on_row,
        again: again(ws, cx),
    };

    inbox_panel_view::view(&model, foot, &shell.theme, &presses, hide)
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
        Docked::Inbox => inbox(shell, ws, hide, cx),
        Docked::Ci => ci(shell, hide, cx),
    })
}

fn ci(
    shell: &Shell,
    hide: impl Fn(&mut Window, &mut gpui::App) + 'static,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let header = shell
        .top
        .as_ref()
        .is_some_and(|top| top.host.loaded())
        .then(|| header_host::header(shell));
    let weak = cx.weak_entity();
    let on_fold: OnFold = Rc::new(move |scope, workflow, open, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.docked.folds.set(scope, workflow, open);
            cx.notify();
        });
    });
    let on_open: OnOpen = Rc::new(|url, _, cx| cx.open_url(&url));

    ci_view::panel(
        &ci_view::body(header.as_ref()),
        (&shell.docked.folds, &on_fold, &on_open),
        status_bar::epoch_ms(),
        &shell.theme,
        hide,
    )
}
