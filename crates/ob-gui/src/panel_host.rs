use std::rc::Rc;
use std::time::Instant;

use gpui::{AnyElement, ClipboardItem, Context, Div, Window, div, px, rgb};
use gpui::{InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _};
use ob_action::Action;
use ob_gui_api::control_ids::DIFF_PANEL_CLOSE;
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane as _, Token};
use ob_gui_diff_gpui::{Command, DiffPane, Effect, Mode, OnPick, Pick};
use ob_proto::gui::DiffPanel;

use super::{Overlay, Shell, header_row, layout_switch};
use crate::context_ring::ContextRing;
use crate::controls::button::{Button, Variant};
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::fonts::Typeset as _;
use crate::overlays::context_menu::{Entry, Item};
use crate::panel::{Change, IDLE, Keyboard, Open, TICK};

pub(super) fn read_panel(shell: &mut Shell, ws: &str, body: &str, cx: &Context<'_, Shell>) -> bool {
    let Ok(read) = serde_json::from_str::<DiffPanel>(body) else {
        return false;
    };
    apply_panel(shell, ws, &read, cx)
}

fn apply_panel(shell: &mut Shell, ws: &str, read: &DiffPanel, cx: &Context<'_, Shell>) -> bool {
    match shell.over.peek.state.apply(ws, read, Instant::now()) {
        Change::None => false,
        Change::Reread => shell.over.peek.fill(read, &shell.theme),
        Change::Opened => {
            shell.over.peek.pane = None;
            shell.over.peek.fill(read, &shell.theme);
            shell.over.peek.keyboard = Some(Keyboard::Take);
            tick_panel(shell, cx);
            true
        }
        Change::Retargeted => {
            shell.over.peek.pane = None;
            shell.over.peek.fill(read, &shell.theme);
            true
        }
        Change::Closed(open) => {
            panel_gone(shell, &open.ws, cx);
            true
        }
    }
}

fn panel_gone(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    shell.over.peek.clear();
    let here = shell.controller.workspaces().focused() == Some(ws);
    shell.over.peek.keyboard = (here && !keyboard_elsewhere(shell)).then_some(Keyboard::Return);
    if shell.diff_column.read.as_deref() == Some(ws) {
        shell.reload_diff(ws.to_owned(), cx);
    }
}

fn tick_panel(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let task = cx.spawn(async move |this, cx| {
        let mut alive = true;
        while alive {
            cx.background_executor().timer(TICK).await;
            alive = this.update(cx, on_tick).unwrap_or(false);
        }
    });
    shell.over.peek.ticking = Some(task);
}

fn keyboard_elsewhere(shell: &Shell) -> bool {
    shell.top_focused || shell.side_list_focused()
}

fn on_tick(shell: &mut Shell, cx: &mut Context<'_, Shell>) -> bool {
    let now = Instant::now();
    if shell.over.peek.state.expired(now) {
        if let Some(open) = shell.over.peek.state.dismiss() {
            panel_gone(shell, &open.ws, cx);
        }
    } else if let Some((ws, seq)) = shell.over.peek.state.due_touch(now) {
        send_panel(shell, Action::DiffPanelTouch, ws, seq, cx);
    }
    cx.notify();

    shell.over.peek.state.current().is_some()
}

fn send_panel(shell: &mut Shell, action: Action, ws: String, seq: u64, cx: &Context<'_, Shell>) {
    let pending = match shell.diffs.prepare_panel(action, &ws, seq) {
        Ok(pending) => pending,
        Err(message) => return panel_failed(shell, ws, seq, message, cx),
    };
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        if let Err(message) = sent {
            this.update(cx, |shell, cx| {
                panel_failed(shell, ws, seq, message, cx);
                cx.notify();
            })
            .unwrap_or_default();
        }
    })
    .detach();
}

fn panel_failed(shell: &mut Shell, ws: String, seq: u64, message: String, cx: &Context<'_, Shell>) {
    shell.over.peek.state.restore(&ws, seq);
    let hidden = shell.over.peek.state.current().is_none();
    if let Some(last) = shell.over.peek.last.clone()
        && hidden
        && last.seq == seq
    {
        apply_panel(shell, &ws, &last, cx);
    }
    shell.diff_error = Some((ws, message));
}

pub(super) fn close_panel(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(open) = shell.over.peek.state.dismiss() else {
        return;
    };
    send_panel(shell, Action::DiffPanelClose, open.ws.clone(), open.seq, cx);
    panel_gone(shell, &open.ws, cx);
}

pub(super) fn settle_panel_keyboard(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    match shell.over.peek.keyboard.take() {
        Some(Keyboard::Take) => {
            shell.focus_top(false);
            shell.focus_turns(false);
            window.focus(&shell.focus, cx);
        }
        Some(Keyboard::Return) => shell.focus_pane(window, cx),
        None => {}
    }
}

fn panel_on_screen(shell: &Shell) -> Option<String> {
    let ws = shell.controller.workspaces().focused()?;
    shell.over.peek.state.open(ws).map(|open| open.ws.clone())
}

fn panel_in_column(shell: &Shell, ws: &str) -> bool {
    shell.full_diff().is_none() && shell.placement(ws) != crate::diff_column::Placement::Hidden
}

pub(super) fn panel_key(shell: &mut Shell, key: &Key, cx: &Context<'_, Shell>) -> bool {
    if panel_on_screen(shell).is_none()
        || shell.overlay != Overlay::None
        || keyboard_elsewhere(shell)
    {
        return false;
    }
    if matches!(key.name.as_str(), "escape" | "q") && key.modifiers == Modifiers::NONE {
        close_panel(shell, cx);
        return true;
    }
    let Some(pane) = shell.over.peek.pane.as_mut() else {
        return false;
    };
    let used = pane.key(key) == KeyOutcome::Consumed;
    if let Some(mode) = copy_from(pane, cx) {
        shell.keep_layout(mode, cx);
    }
    if used {
        shell.over.peek.state.touch(Instant::now());
    }

    used
}

pub(super) fn panel_over_body(shell: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let ws = panel_on_screen(shell)?;
    if shell.overlay != Overlay::None || panel_in_column(shell, &ws) {
        return None;
    }
    panel_area(shell, &ws, cx)
}

pub(super) fn panel_area(
    shell: &mut Shell,
    ws: &str,
    cx: &Context<'_, Shell>,
) -> Option<AnyElement> {
    let open = shell.over.peek.state.open(ws)?.clone();
    let on_pick = panel_pick(cx);
    let narrow = panel_in_column(shell, ws);
    let picked = shell.picked_layout();
    let shared = shell.diff_header.prefs;
    let chosen = shell.over.peek.pane.as_mut()?.sync_prefs(shared);
    if let Some(chosen) = chosen {
        shell.diff_header.prefs = chosen;
        shell.save_layout(cx);
    }
    let pane = shell.over.peek.pane.as_mut()?;
    pane.fit_mode(narrow, picked);
    let mode = pane.state().mode();
    let body = pane.view_picking(&on_pick);
    let header = panel_header(shell, ws, &open, mode, cx);
    let muted = rgb(shell.theme.color(Token::InkMuted).hex());
    let note = open.note.map(|note| {
        div()
            .px(px(f32::from(space::S8)))
            .text_color(muted)
            .child(note)
    });

    Some(
        div()
            .size_full()
            .flex()
            .flex_col()
            .debug_selector(|| "diff-panel".to_owned())
            .capture_any_mouse_down(cx.listener(|shell, _, _, _| {
                shell.over.peek.state.touch(Instant::now());
            }))
            .on_scroll(cx.listener(|shell, _, _, _| {
                shell.over.peek.state.touch(Instant::now());
            }))
            .child(header)
            .children(note)
            .child(div().flex_1().min_h(px(0.0)).child(body))
            .into_any_element(),
    )
}

/// The layout picked in the pane, for the shell to keep.
pub(super) fn copy_from(pane: &mut DiffPane, cx: &Context<'_, Shell>) -> Option<Mode> {
    pane.take_effects()
        .into_iter()
        .fold(None, |picked, effect| {
            match effect {
                Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Effect::Layout(mode) => return Some(mode),
                Effect::None
                | Effect::Patch { .. }
                | Effect::Scope(_)
                | Effect::Send { .. }
                | Effect::Turn(_)
                | Effect::Follow
                | Effect::Reload
                | Effect::FullDiff
                | Effect::ThreadReply { .. }
                | Effect::ThreadResolve { .. }
                | Effect::PendingSave { .. }
                | Effect::PendingDiscard { .. }
                | Effect::PendingSubmit { .. }
                | Effect::Edit { .. }
                | Effect::Viewed { .. } => {}
            }
            picked
        })
}

fn panel_pick(cx: &Context<'_, Shell>) -> OnPick {
    let picker = cx.weak_entity();
    Rc::new(move |pick, _, cx| {
        picker
            .update(cx, |shell, cx| {
                let chosen = shell.over.peek.pane.as_mut().and_then(|pane| {
                    pane.pick(pick);
                    copy_from(pane, cx)
                });
                if let Some(mode) = chosen {
                    shell.keep_layout(mode, cx);
                }
                shell.over.peek.state.touch(Instant::now());
                cx.notify();
            })
            .unwrap_or_default();
    })
}

fn panel_header(shell: &Shell, ws: &str, open: &Open, mode: Mode, cx: &Context<'_, Shell>) -> Div {
    let entries = layout_switch::LAYOUTS
        .iter()
        .zip(layout_switch::LAYOUT_CONTROLS)
        .map(|(&(listed, _, name), control)| {
            let picker = panel_pick(cx);
            let item = Item::new(name).checked(listed == mode);
            Entry::Item(item.on_press(control, move |window, cx| {
                picker(Pick::Command(Command::Layout(listed)), window, cx);
            }))
        })
        .collect();
    let picker = panel_pick(cx);
    let layout = layout_switch::control(
        "diff-panel-layout",
        mode,
        &shell.theme,
        move |pick, window, cx| {
            picker(pick, window, cx);
        },
    );
    let layout = Control {
        width: f32::from(size::CONTROL_BAR * 4),
        inline: layout.into_any_element(),
        entries,
    };
    let left = shell.over.peek.state.left(Instant::now());
    let seconds = (left * IDLE.as_secs_f32()).ceil();
    let closes = format!("Closes in {seconds}s");
    let countdown = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .text_color(rgb(shell.theme.color(Token::InkMuted).hex()))
        .child(ContextRing::share(&shell.theme, left, Token::Focus))
        .child(closes.clone());
    let weak = cx.weak_entity();
    let close = Button::new("diff-panel-close", "Close", &shell.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .on_press(DIFF_PANEL_CLOSE, move |_, _, cx| {
            weak.update(cx, |shell, cx| {
                close_panel(shell, cx);
                cx.notify();
            })
            .unwrap_or_default();
        });
    let counts = format!("+{} \u{2212}{}", open.added, open.removed);
    let header = ViewHeader {
        controls: vec![layout],
        hint: Some(open.title.clone()),
        keep_hint: true,
        end: vec![
            (
                button_width(&counts),
                div()
                    .text_color(rgb(shell.theme.color(Token::InkMuted).hex()))
                    .child(counts.clone())
                    .into_any_element(),
            ),
            (
                button_width(&closes) + f32::from(size::ICON),
                countdown.into_any_element(),
            ),
            (button_width("Close"), close.into_any_element()),
        ],
        ..ViewHeader::default()
    };

    header
        .draw(&shell.theme, shell.diff_width(ws), |entries| {
            header_row::more(shell, "diff-peek", entries, cx)
        })
        .typeset(text::LABEL)
}
