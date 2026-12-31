//! The find field above the Finished list: typing filters it, the arrows move in what is left, Enter gives the keyboard back
//! to the list and Escape clears.

use gpui::{AppContext as _, Context, Entity, Focusable as _, Window};
use gpui_component::input::{InputEvent, InputState};

use super::{Shell, key_of};
use crate::tabs::Tab;

pub(super) struct FinishedFind {
    pub(super) field: Entity<InputState>,
}

impl FinishedFind {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, Shell>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            match event {
                InputEvent::Change => {
                    let typed = field.read(cx).value();
                    search(shell, &typed, cx);
                }
                InputEvent::PressEnter { .. } => window.focus(&shell.focus, cx),
                // The cursor is drawn while the field has the keyboard.
                InputEvent::Focus | InputEvent::Blur => {}
            }
            cx.notify();
        })
        .detach();

        Self { field }
    }

    pub(super) fn typing(&self, window: &Window, cx: &Context<'_, Shell>) -> bool {
        self.field.focus_handle(cx).is_focused(window)
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<'_, Shell>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    pub(super) fn clear(&self, window: &mut Window, cx: &mut Context<'_, Shell>) {
        self.field
            .update(cx, |field, cx| field.set_value("", window, cx));
    }
}

fn search(shell: &mut Shell, typed: &str, cx: &Context<'_, Shell>) {
    if shell.tabs.finished_pane().search(typed) {
        shell.read_picked_summary(cx);
        shell.reveal_finished();
    }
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
