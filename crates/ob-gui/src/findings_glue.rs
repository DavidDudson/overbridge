//! The held findings as a side of the split: gathers what `findings_host.rs` needs from the shell
//! and carries out its effects.

use std::sync::Arc;

use gpui::{AnyElement, Context, Window};
use ob_gui_api::Key;
use ob_gui_diff::CodeRef;
use ob_gui_views::{FetchError, FindingAt, ViewKey};

use super::findings_host::{self, Effect, Press, Then};
use super::{Shell, split_view};
use crate::actions;
use crate::sides::{Content, Side};

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| {
            shell.diff.column.sides.of(side) == Content::Findings
                && !split_view::editor_covers(shell, ws, side)
        })
}

fn shown_ws(shell: &Shell) -> Option<String> {
    let ws = shell.controller.workspaces().focused()?;
    drawn(shell, ws).map(|_| ws.to_owned())
}

fn on_review(shell: &Shell) -> bool {
    let workspaces = shell.controller.workspaces();
    let focused = workspaces.focused();

    workspaces
        .cards()
        .iter()
        .any(|card| card.review && Some(card.ws.as_str()) == focused)
}

/// Reads what the table needs once it is on screen.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shown_ws(shell).filter(|_| on_review(shell)) else {
        return;
    };
    if let Some(key) = shell.findings.want(&ws) {
        shell.read_view(key, cx);
    }
}

pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    shell.findings.wants(key)
}

/// Marks the read old; the next frame reads it again. True when it is the one shown.
pub(super) fn changed(shell: &mut Shell, ws: &str) -> bool {
    let shown = shell.findings.changed(ws);

    shell.tabs.held().changed(ws) || shown
}

pub(super) const fn stale(shell: &mut Shell) {
    shell.findings.stale();
}

/// True when the read changed what is on screen.
pub(super) fn read(shell: &mut Shell, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
    shell.findings.read(key, body)
        && matches!(key, ViewKey::Held(ws) if shown_ws(shell).as_ref() == Some(ws))
}

pub(super) fn focused(shell: &Shell) -> bool {
    !shell.layers.overlay.covers()
        && on_review(shell)
        && shell.controller.workspaces().focused().is_some_and(|ws| {
            shell.findings.focused(ws)
                && drawn(shell, ws).is_some()
                && !shell
                    .diff
                    .column
                    .has_keyboard(ws, shell.diff.column.width())
        })
}

/// Every other taker of the keyboard goes through `Shell::focus_turns`, which calls this.
pub(super) const fn release(shell: &mut Shell) {
    shell.findings.release();
}

pub(super) fn take_keys(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff.column.blur();
    shell.findings.take_keys();
    window.focus(&shell.window.focus, cx);
    cx.notify();
}

/// Puts the findings beside the agent, or gives the keyboard to the side that has them.
pub(super) fn open(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let focused = shell.controller.workspaces().focused().map(str::to_owned);
    if let Some(ws) = focused {
        shell.go_to(&ws, window, cx);
    }
    if split_view::split_sides(shell).is_none() {
        shell.reports.notice = Some("Widen the window to see findings".to_owned());
        cx.notify();
        return;
    }
    if !shell.diff.column.sides.shows(Content::Findings) {
        let side = shell.diff.column.sides.beside_agent();
        let sides = shell.diff.column.sides.picked(side, Content::Findings);
        split_view::set_sides(shell, sides, cx);
    }
    shell.reveal_content(Content::Findings);
    take_keys(shell, window, cx);
}

/// Shows the finding's lines, putting the diff across from the table when no side has it.
fn show(shell: &mut Shell, ws: &str, at: FindingAt, cx: &Context<'_, Shell>) -> bool {
    let Some(side) = drawn(shell, ws) else {
        return false;
    };
    if !shell.diff.column.sides.shows(Content::Diff) {
        let sides = shell.diff.column.sides.picked(side.across(), Content::Diff);
        split_view::set_sides(shell, sides, cx);
    }
    shell.reveal_content(Content::Diff);
    let code = CodeRef {
        // a review workspace holds the one repo of its PR
        repo: String::new(),
        pr: None,
        path: at.file,
        old: false,
        lines: at.line.map(|line| line..=line),
    };
    shell.show_code(ws, code, None, cx);

    true
}

fn keys_after(shell: &mut Shell, then: Then, window: &mut Window, cx: &mut Context<'_, Shell>) {
    match then {
        Then::Stay => take_keys(shell, window, cx),
        Then::Diff => {
            release(shell);
            window.focus(&shell.window.focus, cx);
        }
    }
}

fn post(shell: &Shell, ws: String, call: ob_gui_views::ActionCall, cx: &Context<'_, Shell>) {
    let actions = Arc::clone(&shell.reach.tab_actions);
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { actions::run_off_thread(&actions, &call) })
            .await;
        this.update(cx, |shell, cx| {
            let result = result.map(drop);
            if let Err(why) = &result {
                shell.report(why.clone());
            }
            shell.findings.posted(&ws, &result);
            shell.tabs.held().stale();
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

/// Gives the keyboard back to the agent, on the side showing the finding's diff if it took it.
fn leave(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if let Some(side) = shell.diff.column.sides.side_of(Content::Diff)
        && !shell.diff.column.sides.shows(Content::Claude)
    {
        let sides = shell.diff.column.sides.picked(side, Content::Claude);
        split_view::set_sides(shell, sides, cx);
    }
    shell.reveal_content(Content::Claude);
    shell.focus_tab(window, cx);
}

fn apply(shell: &mut Shell, effect: Effect, window: &mut Window, cx: &mut Context<'_, Shell>) {
    match effect {
        Effect::Post { ws, call } => post(shell, ws, call, cx),
        Effect::Show { ws, at, then } => {
            if show(shell, &ws, at, cx) {
                keys_after(shell, then, window, cx);
            }
        }
        Effect::Leave => leave(shell, window, cx),
    }
}

/// True when the table took the key.
pub(super) fn key(
    shell: &mut Shell,
    key: &Key,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !focused(shell) {
        return false;
    }
    let shown = shown_ws(shell);
    let Some(effects) = shell.findings.key(key, shown.as_deref()) else {
        return false;
    };
    for effect in effects {
        apply(shell, effect, window, cx);
    }

    true
}

pub(super) fn press(
    shell: &mut Shell,
    press: Press,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let shown = shown_ws(shell);
    if let Some(effect) = shell.findings.press(press, shown.as_deref()) {
        apply(shell, effect, window, cx);
    }
    cx.notify();
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    findings_host::area(&shell.findings, &shell.launched.theme, on_review(shell), cx)
}
