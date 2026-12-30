//! The Inbox as a split side: keeps its view read, and a press on a handled message shows its turn. A window too
//! narrow to split docks the same panel in the diff's place.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{AnyElement, Context, Window};
use jiff::Timestamp;
use ob_gui_views::inbox_retry_call;
use ob_gui_views::{FetchError, Selected, ViewKey};
use ob_proto::gui::{Inbox, TopMenuPrAct};

use super::{Overlay, Shell, docked_host, feedback_host, header_host, more_host, split_view};
use crate::docked::{Docked, Read};
use crate::inbox_panel::{self, Handled};
use crate::inbox_panel_view::{self, Foot, OnAgain, OnRow, Presses};
use crate::more_menu::More;
use crate::sides::{Content, Side};

#[derive(Debug, Default)]
pub(super) struct InboxHost {
    read: Read<Inbox>,
    /// The rows opened or closed by hand, for the workspace asked.
    chosen: BTreeMap<String, bool>,
    /// The workspace `chosen` belongs to.
    chosen_for: String,
    /// The workspace last asked for, so a failed read is not asked again on every frame.
    asked: Option<String>,
    /// What the inbox side replaced, to put back when it closes.
    replaced: Option<Content>,
}

#[cfg(test)]
impl InboxHost {
    /// Whether the user left a row open or closed.
    pub(super) fn opened(&self, id: &str) -> Option<bool> {
        self.chosen.get(id).copied()
    }
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| shell.diff_column.sides.of(side) == Content::Inbox)
}

/// Reads the view of the workspace the panel has just come up for. Changes arrive as events. Cheap when nothing changed.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if docked_host::shown(shell) != Some(Docked::Inbox) && drawn(shell, &ws).is_none() {
        shell.inbox.asked = None;
        return;
    }
    if shell.inbox.asked.as_deref() == Some(&ws) {
        return;
    }
    if shell.inbox.chosen_for != ws {
        shell.inbox.chosen.clear();
        shell.inbox.chosen_for.clone_from(&ws);
    }
    shell.inbox.asked = Some(ws.clone());
    shell.read_view(ViewKey::Inbox(ws.clone()), cx);
    // the menu says whether the PR is watched
    more_host::read_menu(shell, &ws, cx);
}

/// Keeps a reply for the focused workspace; true when it changed what is drawn.
pub(super) fn apply(shell: &mut Shell, ws: &str, body: &Result<String, FetchError>) -> bool {
    if shell.controller.workspaces().focused() != Some(ws) {
        return false;
    }
    match docked_host::parsed(body) {
        Ok(inbox) => shell.inbox.read.keep(ws, inbox),
        Err(why) => {
            shell.report(why);
            true
        }
    }
}

/// Shows the inbox beside the agent, and from there gives the side back.
pub(super) fn toggle(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let Some(sides) = split_view::split_sides(shell) else {
        docked_host::toggle(shell, Docked::Inbox, cx);
        sync(shell, cx);
        return;
    };
    let shown = drawn(shell, &ws);
    let (side, content) = match (shown, sides.side_of(Content::Inbox)) {
        (Some(side), _) => (side, sides.restored(shell.inbox.replaced)),
        (None, Some(side)) => (side, Content::Inbox),
        (None, None) => (sides.beside_agent(), Content::Inbox),
    };
    if sides.of(side) != Content::Inbox {
        shell.inbox.replaced = Some(sides.of(side));
    }
    shell.focus_turns(false);
    shell.focus_top(false);
    shell.overlay = Overlay::None;
    docked_host::hide(shell);
    split_view::set_sides(shell, sides.picked(side, content), cx);
    shell.diff_column.reveal(side);
    shell.diff_column.blur();
    docked_host::return_keys(shell);
    sync(shell, cx);
    cx.notify();
}

/// Toggles a panel: the inbox takes a side of the split, any other docks.
pub(super) fn toggle_panel(shell: &mut Shell, panel: Docked, cx: &mut Context<'_, Shell>) {
    match panel {
        Docked::Inbox => toggle(shell, cx),
        Docked::Tasks | Docked::Ci => docked_host::toggle(shell, panel, cx),
        Docked::Feedback => feedback_host::toggle(shell, cx),
    }
}

/// Shows the turns beside the inbox with the turn that started at `at` selected.
fn show_turn(shell: &mut Shell, at: u64, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let ws = shell.controller.workspaces().focused().map(str::to_owned);
    let Some(ws) = ws.filter(|ws| shell.top.as_ref().is_some_and(|top| top.host.ws() == ws)) else {
        return;
    };
    let Some(selected) = shell.top.as_mut().map(|top| top.turns.select(at)) else {
        return;
    };
    if selected == Selected::Gone {
        shell.notice = Some("Its turn is no longer kept".to_owned());
        return;
    }
    let split = split_view::split_sides(shell);
    let hidden = split.is_some_and(|sides| !sides.shows(Content::Turns));
    // the editor keeps its side, so the turns could only take the inbox's
    if hidden && split_view::editor_runs(shell, &ws) {
        shell.notice = Some("Close the editor to see its turn".to_owned());
        return;
    }
    shell.overlay = Overlay::None;
    if let Some(sides) = split {
        let sides = match sides.side_of(Content::Inbox) {
            Some(inbox) if hidden => sides.picked(inbox.across(), Content::Turns),
            _ => shell.sides_with_turns(sides, &ws),
        };
        split_view::set_sides(shell, sides, cx);
        shell.reveal_content(Content::Turns);
    } else {
        docked_host::hide(shell);
    }
    shell.focus_turns(true);
    window.focus(&shell.focus, cx);
}

fn press(
    shell: &mut Shell,
    (id, open, turn): (&str, bool, Handled),
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    shell.inbox.chosen.insert(id.to_owned(), !open);
    match turn {
        Handled::NotYet => shell.notice = Some("Not handled yet".to_owned()),
        // closing a row leaves the sides alone
        Handled::In(at) if !open => show_turn(shell, at, window, cx),
        Handled::Unrecorded if !open => {
            shell.notice = Some("No turn was recorded for it".to_owned());
        }
        Handled::In(_) | Handled::Unrecorded => {}
    }
    cx.notify();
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

pub(super) fn element(
    shell: &Shell,
    ws: &str,
    hide: impl Fn(&mut Window, &mut gpui::App) + 'static,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let read = shell.inbox.read.of(ws);
    let model = inbox_panel::panel(read, &shell.inbox.chosen, Timestamp::now());
    let weak = cx.weak_entity();
    let on_row: OnRow = Rc::new(move |id, open, turn, window, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            press(shell, (id, open, turn), window, cx);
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

/// The side's content, whose Hide gives the side back.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let hide = move |_: &mut Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, toggle);
    };

    element(shell, ws, hide, cx)
}
