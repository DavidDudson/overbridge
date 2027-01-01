//! The find field above the Finished list: typing filters it, the arrows move in what is left, Enter gives the keyboard back
//! to the list and Escape clears.

use gpui::{AppContext as _, Context, Entity, Focusable as _, Window};
use gpui_component::input::{InputEvent, InputState};

use super::{Shell, finished_diff_host, finished_glue};

pub(super) struct FinishedFind {
    pub(super) field: Entity<InputState>,
    pub(super) whole: finished_diff_host::WholeDiff,
}

impl FinishedFind {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, Shell>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
        cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            match event {
                InputEvent::Change => {
                    let typed = field.read(cx).value();
                    finished_glue::search(shell, &typed, cx);
                }
                InputEvent::PressEnter { .. } => window.focus(&shell.window.focus, cx),
                // The cursor is drawn while the field has the keyboard.
                InputEvent::Focus | InputEvent::Blur => {}
            }
            cx.notify();
        })
        .detach();

        Self {
            field,
            whole: finished_diff_host::WholeDiff::default(),
        }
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
