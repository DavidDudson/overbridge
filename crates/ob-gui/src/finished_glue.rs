//! The find field's effects on the shell: filtering the list and the keys the field leaves to it.

use gpui::{Context, Window};
use ob_gui_api::control_ids::FINISHED_RESTART;
use ob_gui_views::{FinishedSection, TurnAct, finished_restart_call};

use super::{Reply, Shell, key_of};
use crate::overlays::dialog::Dialog;
use crate::tabs::Tab;

pub(super) fn search(shell: &mut Shell, typed: &str, cx: &Context<'_, Shell>) {
    if shell.tabs.finished_pane().search(typed) {
        shell.read_picked_unread(cx);
        shell.reveal_finished();
    }
}

pub(super) fn fold(
    shell: &mut Shell,
    section: Option<FinishedSection>,
    cx: &mut Context<'_, Shell>,
) {
    let pane = shell.tabs.finished_pane();

    match section {
        Some(section) => pane.toggle(section),
        None => pane.toggle_all(),
    }
    shell.read_picked_unread(cx);
    cx.notify();
}

/// Confirms starting the finished workspace `ws` again, then asks for it.
pub(super) fn restart(
    shell: &Shell,
    ws: &str,
    at: u64,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let (name, weak) = (ws.to_owned(), cx.weak_entity());

    Dialog::new(
        format!("Start {ws} again?"),
        "Recreates the workspace on the branches it held, with a new branch where the pull request merged, and resumes its agent's conversation.",
        "Start again",
    )
    .on_press(FINISHED_RESTART, move |_, cx| {
        let call = finished_restart_call(&name, at);
        let _gone = weak.update(cx, |shell, cx| shell.post_reply(Reply::Restarted, call, cx));
    })
    .open(&shell.launched.theme, window, cx);
}

pub(super) fn turn(shell: &mut Shell, act: TurnAct, cx: &mut Context<'_, Shell>) {
    shell.tabs.finished_pane().act_turn(act);
    shell.read_picked_unread(cx);
    cx.notify();
}

/// The keys the field leaves to the list; true when one was taken.
pub(super) fn find_key(
    shell: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !shell.finished.typing(window, cx) {
        return false;
    }
    match keystroke.key.as_str() {
        "escape" => {
            shell.finished.clear(window, cx);
            search(shell, "", cx);
            window.focus(&shell.window.focus, cx);
        }
        "up" | "down" => {
            shell.tabs.key(Tab::Finished, &key_of(keystroke));
            shell.read_picked_unread(cx);
            shell.reveal_finished();
        }
        _ => return false,
    }
    cx.notify();

    true
}
