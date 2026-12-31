//! The find field's effects on the shell: filtering the list and the keys the field leaves to it.

use gpui::{Context, Window};
use ob_gui_views::FinishedSection;

use super::{Shell, key_of};
use crate::tabs::Tab;

pub(super) fn search(shell: &mut Shell, typed: &str, cx: &Context<'_, Shell>) {
    if shell.tabs.finished_pane().search(typed) {
        shell.read_picked_summary(cx);
        shell.reveal_finished();
    }
}

/// Folds one section of the summary, or all of them with none named.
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
            window.focus(&shell.focus, cx);
        }
        "up" | "down" => {
            shell.tabs.key(Tab::Finished, &key_of(keystroke));
            shell.read_picked_summary(cx);
            shell.reveal_finished();
        }
        _ => return false,
    }
    cx.notify();

    true
}
