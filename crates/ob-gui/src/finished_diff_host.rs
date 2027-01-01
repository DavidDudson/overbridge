//! A finished workspace's diff: the files its Diff section lists, and the whole of it in a read-only pane over the screen.

use std::rc::Rc;

use gpui::{AnyElement, Context, Window, div, px};
use gpui::{InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _};
use ob_gui_api::control_ids::FINISHED_DIFF_CLOSE;
use ob_gui_api::metrics::size;
use ob_gui_api::{Key, Modifiers, Pane as _, Size};
use ob_gui_diff_gpui::{Command, DiffPane, OnPick, Pick};
use ob_gui_views::ViewKey;
use ob_proto::gui::DiffView;

use super::{Shell, header_row, key_of, layout_switch, panel_host};
use crate::controls::button::{Button, Variant};
use crate::controls::view_header::{Control, ViewHeader, button_width};
use crate::finished_files::{Listed, listed};
use crate::finished_view::waiting_for_diff;
use crate::lines_view;
use crate::overlays::context_menu::{Entry, Item};
use crate::panel::fill_read_only;
use crate::tabs::Tab;

#[derive(Default)]
pub(super) struct WholeDiff {
    pub(super) pane: Option<DiffPane>,
    pub(super) listed: Option<Listed>,
    last: Option<DiffView>,
    ws: Option<String>,
}

/// Follows the picked workspace's diff as it is read and dropped.
pub(super) fn sync(shell: &mut Shell) {
    let found = shell.tabs.finished_shown();
    let (read, ws) = (found.diff(), found.selected());
    let whole = &mut shell.finished.whole;
    // another workspace's diff keeps nothing of this one's place
    if whole.ws.as_deref() != ws {
        whole.pane = None;
        whole.ws = ws.map(str::to_owned);
    } else if whole.last.as_ref() == read {
        return;
    }
    whole.last = read.cloned();
    whole.listed = read.map(listed);
    if let Some(read) = read {
        fill_read_only(&mut whole.pane, &read.repos, &shell.launched.theme);
    }
}

/// Tells the pane its room, which sets how many rows it draws.
pub(super) fn fit(shell: &mut Shell, window: &Window) {
    let Some(pane) = shell.finished.whole.pane.as_mut() else {
        return;
    };
    let height = u32::from(window.viewport_size().height)
        .saturating_sub(u32::from(size::TITLE_BAR))
        .saturating_sub(u32::from(size::PANE_HEADER))
        .saturating_sub(u32::from(size::STATUS_BAR));
    pane.resized(Size {
        width: u32::from(px(shell.header_row.width)),
        height,
    });
}

/// What a view read means for the Finished screen: the next read it owes, and the diff to draw.
pub(super) fn read(shell: &mut Shell, key: &ViewKey, cx: &Context<'_, Shell>) {
    if *key == ViewKey::Finished {
        shell.read_picked_unread(cx);
    }
    sync(shell);
}

pub(super) fn open(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    shell.tabs.finished_pane().open_whole();
    shell.read_picked_unread(cx);
    cx.notify();
}

fn close(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    shell.tabs.finished_pane().close_whole();
    cx.notify();
}

/// Every key without Alt or Ctrl is the diff's while it covers the screen; Escape and q leave it.
pub(super) fn key(
    shell: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if shell.open_tab() != Some(Tab::Finished) || !shell.tabs.finished_shown().whole() {
        return false;
    }
    let key: Key = key_of(keystroke);
    // what another surface is typed into, and the shortcuts sheet, are not the diff's
    if !shell.window.focus.is_focused(window) || key.name == "?" {
        return false;
    }
    if key.modifiers.contains(Modifiers::ALT) || key.modifiers.contains(Modifiers::CTRL) {
        return false;
    }
    if matches!(key.name.as_str(), "escape" | "q") && key.modifiers == Modifiers::NONE {
        close(shell, cx);
        return true;
    }
    if let Some(pane) = shell.finished.whole.pane.as_mut() {
        pane.key(&key);
        if let Some(mode) = panel_host::copy_from(pane, cx) {
            shell.keep_layout(mode, cx);
        }
    }
    cx.notify();

    true
}

fn picker(cx: &Context<'_, Shell>) -> OnPick {
    let shell = cx.weak_entity();
    Rc::new(move |pick, _, cx| {
        shell
            .update(cx, |shell, cx| {
                let chosen = shell.finished.whole.pane.as_mut().and_then(|pane| {
                    pane.pick(pick);
                    panel_host::copy_from(pane, cx)
                });
                if let Some(mode) = chosen {
                    shell.keep_layout(mode, cx);
                }
                cx.notify();
            })
            .unwrap_or_default();
    })
}

fn header(shell: &Shell, cx: &Context<'_, Shell>) -> gpui::Div {
    let title = shell
        .tabs
        .finished_shown()
        .summary()
        .map_or_default(|summary| summary.title.clone().unwrap_or_else(|| summary.ws.clone()));
    let weak = cx.weak_entity();
    let close = Button::new("finished-diff-close", "Close", &shell.launched.theme)
        .in_bar()
        .variant(Variant::Ghost)
        .on_press(FINISHED_DIFF_CLOSE, move |_, _, cx| {
            weak.update(cx, close).unwrap_or_default();
        });
    let layout = shell.finished.whole.pane.as_ref().map(|pane| {
        let mode = pane.state().mode();
        let entries = layout_switch::LAYOUTS
            .iter()
            .zip(layout_switch::LAYOUT_CONTROLS)
            .map(|(&(listed, _, name), control)| {
                let pick = picker(cx);
                let item = Item::new(name).checked(listed == mode);
                Entry::Item(item.on_press(control, move |window, cx| {
                    pick(Pick::Command(Command::Layout(listed)), window, cx);
                }))
            })
            .collect();
        let pick = picker(cx);
        let drawn = layout_switch::control(
            "finished-diff-layout",
            mode,
            &shell.launched.theme,
            move |picked, window, cx| pick(picked, window, cx),
        );

        Control {
            width: f32::from(size::CONTROL_BAR * 4),
            inline: drawn.into_any_element(),
            entries,
        }
    });
    let header = ViewHeader {
        controls: layout.into_iter().collect(),
        hint: Some(title),
        keep_hint: true,
        end: vec![(button_width("Close"), close.into_any_element())],
        ..ViewHeader::default()
    };

    header_row::draw(shell, "finished-diff", header, 0.0, cx)
}

/// The whole diff, while it is asked for.
pub(super) fn area(shell: &mut Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    if !shell.tabs.finished_shown().whole() {
        return None;
    }
    sync(shell);
    let picked = shell.picked_layout();
    let shared = shell.diff.header.prefs;
    if let Some(chosen) = shell
        .finished
        .whole
        .pane
        .as_mut()
        .and_then(|pane| pane.sync_prefs(shared))
    {
        shell.diff.header.prefs = chosen;
        shell.save_layout(cx);
    }
    let on_pick = picker(cx);
    for error in shell.tabs.finished_shown().errors() {
        lines_view::fault(error);
    }
    let waiting = waiting_for_diff(shell.tabs.finished_shown());
    let reading = || div().p_2().child(waiting).into_any_element();
    let body = shell
        .finished
        .whole
        .pane
        .as_mut()
        .map_or_else(reading, |pane| {
            pane.fit_mode(false, picked);
            pane.view_picking(&on_pick)
        });
    let note = shell
        .finished
        .whole
        .listed
        .as_ref()
        .and_then(|listed| listed.note.clone());

    Some(
        div()
            .size_full()
            .flex()
            .flex_col()
            .debug_selector(|| "finished-diff".to_owned())
            .child(header(shell, cx))
            .children(note)
            .child(div().flex_1().min_h(px(0.0)).child(body))
            .into_any_element(),
    )
}
