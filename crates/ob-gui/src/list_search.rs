//! The workspace list's search field, fixed above the list: typing filters it, the arrows move in what is left,
//! Enter opens the selection and Escape clears.

use gpui::{
    AppContext as _, Context, Div, Entity, Focusable as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::input::{InputEvent, InputState};
use ob_gui_api::metrics::space;

use super::{Shell, key_of, review_sidebar};
use crate::controls::text_field::TextField;
use crate::lucide::Lucide;
use crate::tabs::Tab;

/// The share of the column the field takes, at its right edge.
const WIDTH: f32 = 0.75;

pub(super) struct ListSearch {
    pub(super) field: Entity<InputState>,
}

impl ListSearch {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, Shell>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Search workspaces"));
        cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            match event {
                InputEvent::Change => {
                    let typed = field.read(cx).value();
                    search(shell, &typed);
                }
                InputEvent::PressEnter { .. } => open(shell, window, cx),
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

    pub(super) fn row(&self, width: f32, theme: &ob_gui_api::Theme) -> Div {
        let field = TextField::new(&self.field, "", theme)
            .bare()
            .icon(Lucide::Search);

        div()
            .flex()
            .flex_none()
            .justify_end()
            .p(px(f32::from(space::S8)))
            .child(div().w(px(width * WIDTH)).child(field))
    }
}

/// Filters the workspace list and the PR list alike.
fn search(shell: &mut Shell, typed: &str) {
    shell.controller.search(typed);
    shell.tabs.prs_mut().search(typed);
    shell.scroll_to_cursor();
}

fn open(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if !shell.search.typing(window, cx) {
        return;
    }
    // on the PR list the field gives the keyboard back to the selected row
    if shell.open_tab() == Some(Tab::Prs) {
        window.focus(&shell.focus, cx);
        return;
    }
    let selected = shell.controller.workspaces().selected();
    if let Some(ws) = selected.map(|card| card.ws.clone()) {
        shell.go_to(&ws, window, cx);
    }
}

/// The keys the field leaves to the list; true when one was taken.
pub(super) fn search_key(
    shell: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !shell.search.typing(window, cx) {
        return false;
    }
    match keystroke.key.as_str() {
        "escape" => {
            shell
                .search
                .field
                .update(cx, |field, cx| field.set_value("", window, cx));
            search(shell, "");
            window.focus(&shell.focus, cx);
        }
        "up" | "down" if shell.open_tab() == Some(Tab::Prs) => {
            shell.tabs.key(Tab::Prs, &key_of(keystroke));
            review_sidebar::reveal(shell);
        }
        "up" | "down" => {
            // The list's own keys never ask for anything outside the controller.
            let _moved = shell.controller.press(&key_of(keystroke));
            shell.follow_cursor();
        }
        _ => return false,
    }
    cx.notify();

    true
}
