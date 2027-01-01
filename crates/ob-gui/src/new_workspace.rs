//! "New workspace…": the two names asked for, then the `new` action.

use std::sync::Arc;

use gpui::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::WORKSPACE_CREATE;
use ob_gui_api::metrics::space;
use ob_gui_views::new_call;

use super::Shell;
use crate::actions;
use crate::controls::text_field::TextField;
use crate::overlays::dialog::Dialog;

const UNNAMED: &str = "New workspace: it needs a name";

pub(super) fn open(shell: &Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    open_on(shell, "", window, cx);
}

/// The dialog with its repository filled in; an empty `on` leaves it to the user.
pub(super) fn open_on(shell: &Shell, on: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let field = |hint: &'static str, window: &mut Window, cx: &mut Context<'_, Shell>| {
        cx.new(|cx| InputState::new(window, cx).placeholder(hint))
    };
    let repo = field("repository", window, cx);
    let name = field("task name", window, cx);
    let (theme, weak) = (shell.launched.theme.clone(), cx.weak_entity());
    let body = {
        let (repo, name) = (repo.clone(), name.clone());
        move || {
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S8)))
                .child(TextField::new(&repo, "Repository (optional)", &theme))
                .child(TextField::new(&name, "Name", &theme))
                .into_any_element()
        }
    };
    let first = if on.is_empty() {
        repo.clone()
    } else {
        repo.update(cx, |field, cx| field.set_value(on.to_owned(), window, cx));
        name.clone()
    };

    Dialog::new("New workspace", "Its agent starts on the server.", "Create")
        .body(body)
        .on_press(WORKSPACE_CREATE, move |_, cx| {
            let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
            let (name, repo) = (text(&name), text(&repo));
            let _gone = weak.update(cx, |shell, cx| {
                create(shell, &name, &repo, cx);
                cx.notify();
            });
        })
        .open(&shell.launched.theme, window, cx);
    // the dialog's button takes the focus as it opens, so the field takes it after
    window.defer(cx, move |window, cx| {
        first.update(cx, |field, cx| field.focus(window, cx));
    });
}

/// Posted off the window's thread: adding a repository and starting its agent can take minutes.
fn create(shell: &mut Shell, name: &str, repo: &str, cx: &Context<'_, Shell>) {
    if name.is_empty() {
        shell.report(UNNAMED);

        return;
    }
    let actions = Arc::clone(&shell.reach.tab_actions);
    let call = new_call(name, repo);

    cx.spawn(async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { actions::run_off_thread(&actions, &call) })
            .await;
        this.update(cx, |shell, cx| {
            if let Err(message) = result {
                shell.report(message);
            }
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}
