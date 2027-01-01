//! Hold, add repo, new admin workspace and start work item: the few words asked for, then the action.

use std::sync::Arc;

use gpui::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::input::InputState;
use ob_gui_api::control_ids::{
    ControlId, WORKSPACE_ADD_REPO, WORKSPACE_ADMIN, WORKSPACE_HOLD, WORKSPACE_START_ITEM,
};
use ob_gui_api::metrics::space;
use ob_gui_views::{
    ActionCall, ItemStart, add_repo_call, admin_start_call, block_call, item_start,
};

use super::Shell;
use crate::actions;
use crate::controls::text_field::TextField;
use crate::overlays::dialog::Dialog;

/// A field's label and its placeholder.
type Field = (&'static str, &'static str);

type MakeCall = Box<dyn Fn(&[String]) -> Result<ActionCall, Refused>>;

type Reopen = Box<dyn FnOnce(&Shell, &mut Window, &mut Context<'_, Shell>)>;

enum Refused {
    Say(&'static str),
    /// Opens the dialog again, holding what was typed.
    Again(Reopen),
}

/// The words of a dialog, and the call its fields' trimmed values make.
struct Ask<const N: usize> {
    title: String,
    detail: String,
    confirm: &'static str,
    control: ControlId,
    fields: [Field; N],
    /// What the fields hold as the dialog opens.
    filled: [String; N],
    /// The field that takes the keyboard.
    focus: usize,
    call: MakeCall,
}

pub(super) fn hold(shell: &Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let held = ws.to_owned();
    let ask = Ask {
        title: format!("Hold {ws}"),
        detail: "It stops until that workspace merges, or that PR merges or fails.".to_owned(),
        confirm: "Hold",
        control: WORKSPACE_HOLD,
        fields: [("Workspace or PR", "workspace or owner/name#number")],
        filled: Default::default(),
        focus: 0,
        call: Box::new(move |values| match values {
            [on] if !on.is_empty() => Ok(block_call(&held, on)),
            _ => Err(Refused::Say("Hold: it needs a workspace or a PR")),
        }),
    };
    open(shell, ask, window, cx);
}

pub(super) fn add_repo(shell: &Shell, ws: &str, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let into = ws.to_owned();
    let ask = Ask {
        title: format!("Add a repo to {ws}"),
        detail: "A worktree of it is made in the workspace.".to_owned(),
        confirm: "Add",
        control: WORKSPACE_ADD_REPO,
        fields: [("Repository", "repository")],
        filled: Default::default(),
        focus: 0,
        call: Box::new(move |values| match values {
            [repo] if !repo.is_empty() => Ok(add_repo_call(&into, repo)),
            _ => Err(Refused::Say("Add a repo: it needs a repository")),
        }),
    };
    open(shell, ask, window, cx);
}

pub(super) fn admin(shell: &Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let ask = Ask {
        title: "New admin workspace".to_owned(),
        detail: "Its agent starts on the server.".to_owned(),
        confirm: "Start",
        control: WORKSPACE_ADMIN,
        fields: [
            ("Name (optional)", "home"),
            ("Repositories (optional)", "space separated"),
        ],
        filled: Default::default(),
        focus: 0,
        call: Box::new(|values| match values {
            [name, repos] => Ok(admin_start_call(name, repos)),
            _ => Err(Refused::Say("New admin workspace: unreadable fields")),
        }),
    };
    open(shell, ask, window, cx);
}

struct ItemForm {
    /// What the focused workspace holds; one repo there needs no naming.
    held: Vec<String>,
    filled: [String; 3],
    detail: String,
    focus: usize,
}

impl ItemForm {
    /// Opens again with what was typed, saying `detail` at `focus`.
    fn again(&self, filled: [String; 3], detail: String, focus: usize) -> Refused {
        let form = Self {
            held: self.held.clone(),
            filled,
            detail,
            focus,
        };

        Refused::Again(Box::new(move |shell, window, cx| {
            item_form(shell, form, window, cx);
        }))
    }
}

pub(super) fn start_item(
    shell: &Shell,
    held: Vec<String>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let form = ItemForm {
        held,
        filled: Default::default(),
        detail: "Its agent starts on the server.".to_owned(),
        focus: 0,
    };
    item_form(shell, form, window, cx);
}

fn item_form(shell: &Shell, form: ItemForm, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let ask = Ask {
        title: "Start work item".to_owned(),
        detail: form.detail.clone(),
        confirm: "Start",
        control: WORKSPACE_START_ITEM,
        fields: [
            ("Item id", "123 or ENG-123"),
            ("Repository (optional)", "needed when more than one fits"),
            ("First prompt (optional)", "runs the item loop when empty"),
        ],
        filled: form.filled.clone(),
        focus: form.focus,
        call: Box::new(move |values| match values {
            [id, repo, prompt] => {
                let typed = || [id.clone(), repo.clone(), prompt.clone()];
                match item_start(id, repo, prompt, &form.held) {
                    ItemStart::Run(call) => Ok(call),
                    ItemStart::AskRepo => Err(form.again(typed(), which_repo(id, &form.held), 1)),
                    ItemStart::NoId => {
                        Err(form.again(typed(), "It needs an item id.".to_owned(), 0))
                    }
                    ItemStart::Refused(why) => Err(form.again(typed(), why, 0)),
                }
            }
            _ => Err(Refused::Say("Start work item: unreadable fields")),
        }),
    };
    open(shell, ask, window, cx);
}

fn which_repo(id: &str, held: &[String]) -> String {
    let asked = format!("Which repository is {id} in?");
    if held.is_empty() {
        return asked;
    }

    format!("{asked} One of: {}", held.join(", "))
}

fn open<const N: usize>(
    shell: &Shell,
    ask: Ask<N>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let mut filled = ask.filled.into_iter();
    let inputs = ask.fields.map(|(label, hint)| {
        let value = filled.next().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(value)
        });
        (label, input)
    });
    let (theme, weak) = (shell.launched.theme.clone(), cx.weak_entity());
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
    let first: Option<Entity<InputState>> = inputs.get(ask.focus).map(|(_, input)| input.clone());
    let call = ask.call;

    Dialog::new(ask.title, ask.detail, ask.confirm)
        .body(body)
        .on_press(ask.control, move |window, cx| {
            let values: Vec<String> = inputs
                .iter()
                .map(|(_, input)| input.read(cx).value().trim().to_owned())
                .collect();
            let _gone = weak.update(cx, |shell, cx| {
                match call(&values) {
                    Ok(call) => send(shell, call, cx),
                    Err(Refused::Say(why)) => shell.report(why),
                    Err(Refused::Again(reopen)) => reopen(shell, window, cx),
                }
                cx.notify();
            });
        })
        .open(&shell.launched.theme, window, cx);
    // the dialog's button takes the focus as it opens, so the field takes it after
    if let Some(first) = first {
        window.defer(cx, move |window, cx| {
            first.update(cx, |field, cx| field.focus(window, cx));
        });
    }
}

/// Posted off the window's thread: a worktree or an agent can take minutes to start.
fn send(shell: &Shell, call: ActionCall, cx: &Context<'_, Shell>) {
    let actions = Arc::clone(&shell.reach.tab_actions);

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
