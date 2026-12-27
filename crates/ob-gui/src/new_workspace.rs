//! "New workspace…": the two names asked for, then the `new` action.

use gpui::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::metrics::space;
use ob_gui_views::new_call;

use super::Shell;
use crate::controls::text_field::TextField;
use crate::overlays::dialog::Dialog;

const UNNAMED: &str = "New workspace: it needs a name";

pub(super) fn open(shell: &Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let field = |hint: &'static str, window: &mut Window, cx: &mut Context<'_, Shell>| {
        cx.new(|cx| InputState::new(window, cx).placeholder(hint))
    };
    let repo = field("repository", window, cx);
    let name = field("task name", window, cx);
    let (theme, weak) = (shell.theme.clone(), cx.weak_entity());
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
    let typed = name.clone();

    Dialog::new("New workspace", "Its agent starts on the server.", "Create")
        .body(body)
        .on_confirm(move |_, cx| {
            let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
            let (name, repo) = (text(&name), text(&repo));
            let _gone = weak.update(cx, |shell, cx| {
                create(shell, &name, &repo);
                cx.notify();
            });
        })
        .open(&shell.theme, window, cx);
    // the dialog's button takes the focus as it opens, so the field takes it after
    window.defer(cx, move |window, cx| {
        typed.update(cx, |field, cx| field.focus(window, cx));
    });
}

fn create(shell: &mut Shell, name: &str, repo: &str) {
    if name.is_empty() {
        shell.report(UNNAMED);
    } else if let Err(message) = shell.actions.post(&new_call(name, repo)) {
        shell.report(message);
    }
}
