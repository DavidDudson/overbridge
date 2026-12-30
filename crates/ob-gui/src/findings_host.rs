//! The held findings as a side of the split: a table whose rows show their code in the diff.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use ob_gui_api::control_ids::{FINDINGS_KEEP, FINDINGS_KEEP_ALL};
use ob_gui_api::metrics::{size, space};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Token};
use ob_gui_diff::CodeRef;
use ob_gui_views::{FetchError, FindingsPane, ViewKey, ViewLine};

use super::{Shell, split_view};
use crate::actions;
use crate::controls::button::Button;
use crate::lines_view;
use crate::sides::{Content, Side};
use crate::table_view::{self, Scrolls};
use crate::top_host::Prefetched;

#[derive(Default)]
pub(super) struct FindingsHost {
    model: FindingsPane,
    scrolls: Scrolls,
    /// Whether the table was last given the keyboard.
    keys: bool,
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| {
            shell.diff_column.sides.of(side) == Content::Findings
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
    if let Some(key) = shell.findings.model.want(Some(&ws)) {
        shell.read_view(key, cx);
    }
}

pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    matches!(key, ViewKey::Held(ws) if shell.findings.model.ws() == Some(ws))
}

/// Marks the read old; the next frame reads it again. True when it is the one shown.
pub(super) fn changed(shell: &mut Shell, ws: &str) -> bool {
    let shown = shell.findings.model.changed(ws);

    shell.tabs.held().changed(ws) || shown
}

pub(super) const fn stale(shell: &mut Shell) {
    shell.findings.model.stale();
}

/// True when the read changed what is on screen.
pub(super) fn read(shell: &mut Shell, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
    let ViewKey::Held(ws) = key else {
        return false;
    };
    let fetch = Prefetched {
        path: key.path(),
        body: body.clone(),
    };

    shell.findings.model.apply(ws, &fetch) && shown_ws(shell).as_ref() == Some(ws)
}

pub(super) fn focused(shell: &Shell) -> bool {
    shell.findings.keys
        && !shell.overlay.covers()
        && on_review(shell)
        && shell.controller.workspaces().focused().is_some_and(|ws| {
            // the table still holds the last review's rows until this one's read lands
            shell.findings.model.ws() == Some(ws)
                && drawn(shell, ws).is_some()
                && !shell
                    .diff_column
                    .has_keyboard(ws, shell.diff_column.width())
        })
}

/// Every other taker of the keyboard goes through `Shell::focus_turns`, which calls this.
pub(super) const fn release(shell: &mut Shell) {
    shell.findings.keys = false;
}

pub(super) fn take_keys(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff_column.blur();
    shell.findings.keys = true;
    window.focus(&shell.focus, cx);
    cx.notify();
}

/// Who has the keyboard after the diff shows a finding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    Stay,
    Diff,
}

/// Puts the findings beside the agent, or gives the keyboard to the side that has them.
pub(super) fn open(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let focused = shell.controller.workspaces().focused().map(str::to_owned);
    if let Some(ws) = focused {
        shell.go_to(&ws, window, cx);
    }
    if split_view::split_sides(shell).is_none() {
        shell.notice = Some("Widen the window to see findings".to_owned());
        cx.notify();
        return;
    }
    if !shell.diff_column.sides.shows(Content::Findings) {
        let side = shell.diff_column.sides.beside_agent();
        let sides = shell.diff_column.sides.picked(side, Content::Findings);
        split_view::set_sides(shell, sides, cx);
    }
    shell.reveal_content(Content::Findings);
    take_keys(shell, window, cx);
}

/// Shows the picked finding's lines, putting the diff across from the table when no side has it.
fn show(shell: &mut Shell, then: Then, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let (Some(ws), Some(at)) = (shown_ws(shell), shell.findings.model.at()) else {
        return;
    };
    let Some(side) = drawn(shell, &ws) else {
        return;
    };
    if !shell.diff_column.sides.shows(Content::Diff) {
        let sides = shell.diff_column.sides.picked(side.across(), Content::Diff);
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
    shell.show_code(&ws, code, None, cx);
    match then {
        Then::Stay => take_keys(shell, window, cx),
        Then::Diff => {
            release(shell);
            window.focus(&shell.focus, cx);
        }
    }
}

fn post(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let (Some(call), Some(ws)) = (
        shell.findings.model.take_call(),
        shell.findings.model.ws().map(str::to_owned),
    ) else {
        return;
    };
    let actions = Arc::clone(&shell.tab_actions);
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
            shell
                .findings
                .model
                .posted(&ws, &result.map(|()| String::new()));
            shell.tabs.held().stale();
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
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
    if key.modifiers == Modifiers::NONE && key.name == "escape" {
        release(shell);
        // showing a finding's diff may have taken the agent's side
        if let Some(side) = shell.diff_column.sides.side_of(Content::Diff)
            && !shell.diff_column.sides.shows(Content::Claude)
        {
            let sides = shell.diff_column.sides.picked(side, Content::Claude);
            split_view::set_sides(shell, sides, cx);
        }
        shell.reveal_content(Content::Claude);
        shell.focus_tab(window, cx);
        return true;
    }
    if key.modifiers == Modifiers::NONE && key.name == "enter" {
        show(shell, Then::Diff, window, cx);
        return true;
    }
    let before = shell.findings.model.table().selected;
    let used = shell.findings.model.key(key) == KeyOutcome::Consumed;
    post(shell, cx);
    let after = shell.findings.model.table().selected;
    if let Some(row) = after.filter(|_| after != before) {
        shell
            .findings
            .scrolls
            .list
            .scroll_to_item(row, ScrollStrategy::Nearest);
        // a sort moves the row, not the pick
        if matches!(key.name.as_str(), "j" | "k" | "g" | "up" | "down") {
            show(shell, Then::Stay, window, cx);
        }
    }

    used
}

fn buttons(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let table = shell.findings.model.table();
    let kept = table
        .selected
        .and_then(|at| table.rows.get(at))
        .and_then(|row| row.cells.last())
        .map(|state| state.text != "dropped");
    let weak = cx.weak_entity();
    let keep = Button::new(
        "findings-keep",
        if kept == Some(true) { "Drop" } else { "Keep" },
        &shell.theme,
    )
    .disabled(kept.is_none())
    .on_press(FINDINGS_KEEP, move |_, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.findings.model.toggle();
            post(shell, cx);
            cx.notify();
        });
    });
    let weak = cx.weak_entity();
    let all = Button::new("findings-keep-all", "Keep or drop all", &shell.theme)
        .disabled(table.rows.is_empty())
        .on_press(FINDINGS_KEEP_ALL, move |_, _, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                shell.findings.model.toggle_all();
                post(shell, cx);
                cx.notify();
            });
        });

    div()
        .flex()
        .flex_none()
        .gap(px(f32::from(space::S8)))
        .p(px(f32::from(space::S8)))
        .child(keep)
        .child(all)
        .into_any_element()
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    if !on_review(shell) {
        let none = ViewLine::plain("Only a review workspace holds findings", Token::InkMuted);
        return lines_view::lines(&[none], &shell.theme).into_any_element();
    }

    let model = &shell.findings.model;
    let table = Rc::new(model.table());
    let status = model.status();
    let detail = model.detail();
    let weak = cx.weak_entity();
    let rows = cx.weak_entity();
    let body = (!table.rows.is_empty()).then(|| {
        table_view::table(
            &table,
            &shell.theme,
            &shell.findings.scrolls,
            move |column, _, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    shell.findings.model.sort_by(column);
                    cx.notify();
                });
            },
            move |id, window, cx| {
                let _gone = rows.update(cx, |shell, cx| {
                    shell.findings.model.select(id);
                    show(shell, Then::Stay, window, cx);
                    cx.notify();
                });
            },
        )
    });

    div()
        .size_full()
        .flex()
        .flex_col()
        .capture_any_mouse_down(cx.listener(|shell, _, window, cx| take_keys(shell, window, cx)))
        .child(buttons(shell, cx))
        .children(body)
        .child(lines_view::listed_wrapping(&status, &shell.theme))
        .children((!detail.is_empty()).then(|| {
            div()
                .id("findings-detail")
                .flex_none()
                .max_h(px(f32::from(size::ROW) * 6.0))
                .overflow_y_scroll()
                .p(px(f32::from(space::S8)))
                .child(lines_view::listed_wrapping(&detail, &shell.theme))
        }))
        .into_any_element()
}
