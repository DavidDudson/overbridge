//! The shown workspace's requests as a side of the split, and on the orchestrator's screen those no workspace owns.

use std::cell::Cell;
use std::collections::BTreeSet;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, Styled as _, Window, div,
};
use ob_gui_api::control_ids::{HEADER_PROPOSALS, HEADER_REQUESTS};
use ob_gui_api::{Key, KeyOutcome, Modifiers};
use ob_gui_views::RequestScope;

use super::{
    Cover, Dialog, Overlay, Shell, content_host, header_host, header_row, pending_side,
    proposals_side, request_presses,
};
use crate::controls::button::Button;
use crate::requests_view;
use crate::sides::Content;
use crate::tabs::Tab;

#[derive(Debug, Default)]
pub(super) struct RequestsSide {
    /// The pane's side has the keyboard.
    keys: bool,
    /// Shown on the orchestrator's screen, in its terminal's place.
    root: bool,
    /// What the pane covered on its side, to put back when it closes.
    pub(super) replaced: Option<Content>,
    scroll: ScrollHandle,
    anchor: Option<usize>,
    /// The last render drew the pane, so the bounds of its card are the ones on screen.
    drawn: Cell<bool>,
}

fn listed(shell: &Shell) -> BTreeSet<String> {
    let cards = shell.controller.workspaces().cards();

    cards.iter().map(|card| card.ws.clone()).collect()
}

/// What the screen shown lists.
pub(super) fn scope(shell: &Shell) -> RequestScope {
    if shell.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
        return RequestScope::Outside(listed(shell));
    }
    let focused = shell.controller.workspaces().focused();

    RequestScope::Workspace(focused.map_or_else(String::new, str::to_owned))
}

/// Lists what the screen shows. True when the scope or the picked card changed since the last call.
fn follow(shell: &mut Shell) -> bool {
    let scope = scope(shell);
    let rescoped = shell.requests.show(scope);
    let cursor = Some(shell.requests.cursor());
    let moved = rescoped || shell.asks.anchor != cursor;
    if moved {
        shell.asks.anchor = cursor;
        shell.asks.scroll.scroll_to_top_of_item(0);
    }

    moved
}

/// Once a render, before anything is drawn.
pub(super) fn sync(shell: &mut Shell) {
    shell.asks.drawn.set(false);
    shell.requests.tick();
    follow(shell);
}

/// Whether the last render drew the pane.
pub(super) const fn drawn(shell: &Shell) -> bool {
    shell.asks.drawn.get()
}

/// Whether the orchestrator's screen shows the pane.
pub(super) fn on_root(shell: &Shell) -> bool {
    shell.asks.root && shell.layers.overlay == Overlay::Tab(Tab::Orchestrator)
}

pub(super) fn focused(shell: &Shell) -> bool {
    on_root(shell)
        || shell.asks.keys
            && !shell.tops.focused
            && shell.controller.workspaces().focused().is_some_and(|ws| {
                content_host::on_screen(shell, ws, Content::Requests).is_some()
                    && !pending_side::diff_has_keys(shell, ws)
            })
}

/// Every other taker of the keyboard goes through `Shell::focus_turns`, which calls this.
pub(super) const fn release(shell: &mut Shell) {
    shell.asks.keys = false;
}

pub(super) fn take_keys(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff.column.blur();
    shell.asks.keys = true;
    window.focus(&shell.window.focus, cx);
}

/// The pane has just come up: it takes the keyboard and reads the list again.
pub(super) fn opened(shell: &mut Shell, cx: &Context<'_, Shell>) {
    shell.asks.keys = true;
    raised(shell);
    Shell::run_job(shell.requests.reader(), cx);
}

/// Starts on the first request that waits, from the top of its card.
pub(super) fn raised(shell: &mut Shell) {
    shell.asks.scroll = ScrollHandle::new();
    shell.asks.anchor = None;
    shell.requests.reland();
}

/// The chord, the palette and the header's count: brings the pane up, gives it the keyboard, or closes it.
pub(super) fn press(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
        show_on_root(shell, !shell.asks.root, window, cx);
        return;
    }
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        shell.toggle_tab(Tab::Orchestrator, window, cx);
        show_on_root(shell, true, window, cx);
        return;
    };
    if content_host::on_screen(shell, &ws, Content::Requests).is_some() && !focused(shell) {
        take_keys(shell, window, cx);
    } else {
        content_host::toggle(shell, Content::Requests, cx);
        if content_host::on_screen(shell, &ws, Content::Requests).is_some() {
            take_keys(shell, window, cx);
        }
    }
}

/// The palette's entry: brings the pane up with the keyboard, and never closes it.
pub(super) fn show(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.layers.cover = Cover::None;
    shell.diff.column.enlarged = None;
    if !focused(shell) {
        press(shell, window, cx);
    }
}

fn show_on_root(shell: &mut Shell, show: bool, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.asks.root = show;
    if show {
        proposals_side::leave_root(shell);
        opened(shell, cx);
        window.focus(&shell.window.focus, cx);
    } else {
        shell.focus_overlay(window, cx);
    }
}

/// Opening the orchestrator's screen starts on its terminal.
pub(super) const fn leave_root(shell: &mut Shell) {
    shell.asks.root = false;
}

pub(super) fn wants_escape(shell: &Shell) -> bool {
    focused(shell) && shell.requests.wants_escape()
}

/// Nothing floats over the pane, which an approval needs.
pub(super) fn uncovered(shell: &Shell) -> bool {
    shell.layers.cover == Cover::None
        && shell.layers.dialog == Dialog::Closed
        && !shell.menus.needed.open
        && !shell.menus.milestones.open
        && shell.menus.popover.open().is_none()
        && !header_host::menu_shown(shell)
        && !header_row::menu_open(shell)
        && shell.more.menu.sides.open.is_none()
}

/// Whether the whole card can be seen, which an approval needs.
pub(super) fn whole(shell: &Shell) -> bool {
    shell.asks.drawn.get() && uncovered(shell) && requests_view::card_in_view(&shell.asks.scroll)
}

/// True when the pane used it.
pub(super) fn key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !(focused(shell) && shell.asks.drawn.get()) || shell.full_diff().is_some() {
        return false;
    }
    if shell.requests_key(key, typed, cx) == KeyOutcome::Consumed {
        cx.notify();
        return true;
    }
    if key.modifiers != Modifiers::NONE || !matches!(key.name.as_str(), "q" | "escape") {
        return false;
    }
    if on_root(shell) {
        show_on_root(shell, false, window, cx);
    } else {
        content_host::toggle(shell, Content::Requests, cx);
    }
    cx.notify();

    true
}

/// A key or button that may decide: the list and the card's place are settled first.
pub(super) fn settle(shell: &mut Shell) {
    let moved = follow(shell);
    let whole = !moved && whole(shell);
    shell.requests.set_whole(whole);
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    shell.asks.drawn.set(true);
    let presses = request_presses(cx.weak_entity());

    div()
        .size_full()
        .min_h_0()
        .debug_selector(|| "requests-pane".to_owned())
        .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
            // a press may be aimed at the diff this has just covered, so the first only moves the keyboard
            if pending_side::covers(shell, Content::Requests) && !focused(shell) {
                cx.stop_propagation();
                cx.notify();
            }
            take_keys(shell, window, cx);
        }))
        .child(requests_view::panel(
            &shell.requests.sections(),
            &shell.launched.theme,
            &shell.asks.scroll,
            &presses,
        ))
        .into_any_element()
}

/// What waits and no listed workspace owns, counted on the orchestrator's header.
pub(super) fn header_buttons(shell: &Shell, cx: &Context<'_, Shell>) -> Vec<AnyElement> {
    let outside = RequestScope::Outside(listed(shell));
    let proposals = shell.proposals.waiting(&outside);
    let requests = shell.requests.waiting(&outside);
    let requests_button = (requests > 0 || on_root(shell)).then(|| {
        let held = cx.weak_entity();
        let button = Button::new(
            "header-requests",
            format!("Requests {requests}"),
            &shell.launched.theme,
        )
        .in_bar()
        .on_press(HEADER_REQUESTS, move |_, window, cx| {
            let _gone = held.update(cx, |shell, cx| {
                press(shell, window, cx);
                cx.notify();
            });
        });
        div()
            .debug_selector(|| "header-requests".to_owned())
            .child(button)
            .into_any_element()
    });
    let proposals_button = (proposals > 0 || proposals_side::on_root(shell)).then(|| {
        let held = cx.weak_entity();
        let button = Button::new(
            "header-proposals",
            format!("Proposals {proposals}"),
            &shell.launched.theme,
        )
        .in_bar()
        .on_press(HEADER_PROPOSALS, move |_, window, cx| {
            let _gone = held.update(cx, |shell, cx| {
                proposals_side::press(shell, window, cx);
                cx.notify();
            });
        });
        div()
            .debug_selector(|| "header-proposals".to_owned())
            .child(button)
            .into_any_element()
    });

    requests_button
        .into_iter()
        .chain(proposals_button)
        .collect()
}

/// How many of `ws`'s requests wait.
pub(super) fn waiting_in(shell: &Shell, ws: &str) -> usize {
    shell
        .requests
        .waiting(&RequestScope::Workspace(ws.to_owned()))
}
