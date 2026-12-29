//! Hold, add repo and new admin workspace: the few words asked for, then the action.

use std::sync::Arc;

use gpui::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::{ControlId, WORKSPACE_ADD_REPO, WORKSPACE_ADMIN, WORKSPACE_HOLD};
use ob_gui_api::metrics::space;
use ob_gui_views::{ActionCall, add_repo_call, admin_start_call, block_call};

use super::Shell;
use crate::actions;
use crate::controls::text_field::TextField;
use crate::overlays::dialog::Dialog;

/// A field's label and its placeholder.
type Field = (&'static str, &'static str);

type MakeCall = Box<dyn Fn(&[String]) -> Result<ActionCall, &'static str>>;

/// The words of a dialog, and the call its fields' trimmed values make.
struct Ask<const N: usize> {
    title: String,
    detail: &'static str,
    confirm: &'static str,
    control: ControlId,
    fields: [Field; N],
    call: MakeCall,
}

pub(super) fn hold(shell: &Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let held = ws.to_owned();
    let ask = Ask {
        title: format!("Hold {ws}"),
        detail: "It stops until that workspace merges, or that PR merges or fails.",
        confirm: "Hold",
        control: WORKSPACE_HOLD,
        fields: [("Workspace or PR", "workspace or owner/name#number")],
        call: Box::new(move |values| match values {
            [on] if !on.is_empty() => Ok(block_call(&held, on)),
            _ => Err("Hold: it needs a workspace or a PR"),
        }),
    };
    open(shell, ask, window, cx);
}

pub(super) fn add_repo(shell: &Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let into = ws.to_owned();
    let ask = Ask {
        title: format!("Add a repo to {ws}"),
        detail: "A worktree of it is made in the workspace.",
        confirm: "Add",
        control: WORKSPACE_ADD_REPO,
        fields: [("Repository", "repository")],
        call: Box::new(move |values| match values {
            [repo] if !repo.is_empty() => Ok(add_repo_call(&into, repo)),
            _ => Err("Add a repo: it needs a repository"),
        }),
    };
    open(shell, ask, window, cx);
}

pub(super) fn admin(shell: &Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let ask = Ask {
        title: "New admin workspace".to_owned(),
        detail: "Its agent starts on the server.",
        confirm: "Start",
        control: WORKSPACE_ADMIN,
        fields: [
            ("Name (optional)", "home"),
            ("Repositories (optional)", "space separated"),
        ],
        call: Box::new(|values| match values {
            [name, repos] => Ok(admin_start_call(name, repos)),
            _ => Err("New admin workspace: unreadable fields"),
        }),
    };
    open(shell, ask, window, cx);
}

fn open<const N: usize>(
    shell: &Shell,
    ask: Ask<N>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let inputs = ask.fields.map(|(label, hint)| {
        (
            label,
            cx.new(|cx| InputState::new(window, cx).placeholder(hint)),
        )
    });
    let (theme, weak) = (shell.theme.clone(), cx.weak_entity());
    let body = {
        let inputs = inputs.clone();
        move || {
            div()
                .flex()
                .flex_col()
                .gap(px(f32::from(space::S8)))
                .children(
                    inputs
                        .iter()
                        .map(|(label, input)| TextField::new(input, *label, &theme)),
                )
                .into_any_element()
        }
    };
    let first: Option<Entity<InputState>> = inputs.first().map(|(_, input)| input.clone());
    let call = ask.call;

    Dialog::new(ask.title, ask.detail, ask.confirm)
        .body(body)
        .on_press(ask.control, move |_, cx| {
            let values: Vec<String> = inputs
                .iter()
                .map(|(_, input)| input.read(cx).value().trim().to_owned())
                .collect();
            let _gone = weak.update(cx, |shell, cx| {
                match call(&values) {
                    Ok(call) => send(shell, call, cx),
                    Err(why) => shell.report(why),
                }
                cx.notify();
            });
        })
        .open(&shell.theme, window, cx);
    // the dialog's button takes the focus as it opens, so the field takes it after
    if let Some(first) = first {
        window.defer(cx, move |window, cx| {
            first.update(cx, |field, cx| field.focus(window, cx));
        });
    }
}

/// Posted off the window's thread: a worktree or an agent can take minutes to start.
fn send(shell: &Shell, call: ActionCall, cx: &Context<'_, Shell>) {
    let actions = Arc::clone(&shell.tab_actions);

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
