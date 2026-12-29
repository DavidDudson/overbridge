//! Picking a block of the artifact shown, the comment list under it and sending it to the agent.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{ARTIFACTS_BLOCK, ARTIFACTS_COMMENT, ARTIFACTS_PICK, ARTIFACTS_SEND};
use ob_gui_api::metrics::{radius, size, space, text};
use ob_gui_api::{Key, Token};

use super::super::{Cover, Overlay, Shell};
use crate::artifact_comments::{Comment, Draft, Id, Pressed, blocks};
use crate::click_log::Press as _;
use crate::controls::button::Button;
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::view_header::{Control, OnPress};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::screens::Screen;

/// The artifact shown beside the agent, when its keys are the window's.
pub(in super::super) fn live(shell: &Shell) -> Option<Id> {
    let ws = shell.controller.workspaces().focused()?;
    let uncovered = shell.controller.screen() == Screen::Fleet
        && shell.cover == Cover::None
        && (shell.overlay == Overlay::None && shell.open_tab().is_none() || shell.panel_idle())
        && shell.full_diff().is_none()
        && !shell.top_focused
        && !shell.turns_focused()
        && shell.diff_workspace().is_none();
    (uncovered && super::drawn(shell, ws).is_some())
        .then(|| shown(shell))
        .flatten()
}

/// The artifact whose text is shown.
fn shown(shell: &Shell) -> Option<Id> {
    let model = &shell.artifacts.model;
    model.text()?;
    model.row().map(|row| (row.ws.clone(), row.id.clone()))
}

/// Takes the comment keys: every unchorded one while a comment is written.
pub(in super::super) fn key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    cx: &Context<'_, Shell>,
) -> bool {
    let id = live(shell);
    press(shell, id, key, typed, cx)
}

/// The same keys in the artifacts' own window, which nothing in the main window covers.
pub(in super::super) fn popped_key(
    shell: &mut Shell,
    key: &Key,
    typed: Option<&str>,
    cx: &Context<'_, Shell>,
) -> bool {
    let id = shown(shell);
    press(shell, id, key, typed, cx)
}

fn press(
    shell: &mut Shell,
    id: Option<Id>,
    key: &Key,
    typed: Option<&str>,
    cx: &Context<'_, Shell>,
) -> bool {
    let Some(id) = id else {
        return false;
    };
    match shell.artifacts.comments.key(&id, key, typed) {
        Pressed::Ignored => false,
        Pressed::Changed => true,
        Pressed::Send => {
            send(shell, cx);
            true
        }
    }
}

fn send(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let model = &shell.artifacts.model;
    let Some((row, body)) = model.row().zip(model.text()) else {
        return;
    };
    let id = (row.ws.clone(), row.id.clone());
    // A root artifact has no agent of its own, so the workspace looking at it gets the comments.
    let ws = if row.ws == "@root" {
        shell.controller.workspaces().focused().map(str::to_owned)
    } else {
        Some(row.ws.clone())
    };
    let name = row.path.as_deref().unwrap_or(&row.title);
    let Some(ws) = ws else {
        return;
    };
    let Some(message) = shell.artifacts.comments.send(&id, name, &blocks(body)) else {
        return;
    };
    let pending = match shell.diffs.prepare_send(&ws, &message) {
        Ok(pending) => pending,
        Err(why) => return sent(shell, &ws, Err(why)),
    };
    cx.spawn(async move |this, cx| {
        let reply = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| {
            sent(shell, &ws, reply);
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn sent(shell: &mut Shell, ws: &str, reply: Result<(), String>) {
    shell.artifacts.comments.settle(reply.is_ok());
    if let Err(why) = reply {
        shell.report(format!("{ws}: comments not sent: {why}"));
    }
}

fn update(
    cx: &Context<'_, Shell>,
    run: impl Fn(&mut Shell, &mut Context<'_, Shell>) + 'static,
) -> OnPress {
    let weak = cx.weak_entity();
    std::rc::Rc::new(move |_, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            run(shell, cx);
            cx.notify();
        });
    })
}

/// The header's switch for picking a block.
pub(super) fn pick_control(shell: &Shell, cx: &Context<'_, Shell>) -> Option<Control> {
    shown(shell)?;
    let toggle = update(cx, |shell, _| shell.artifacts.comments.toggle_picking());
    Some(Control::button(
        ("artifacts-pick", ARTIFACTS_PICK),
        "Comment".to_owned(),
        Some(shell.artifacts.comments.picking()),
        &shell.theme,
        &toggle,
    ))
}

/// The same toggle as an icon, for Full's bar.
pub(in super::super) fn pick_button(shell: &Shell, cx: &Context<'_, Shell>) -> Option<IconButton> {
    shown(shell)?;
    let weak = cx.weak_entity();
    let button = IconButton::new(
        "view-comment",
        Lucide::MessageSquare,
        "Comment on a paragraph",
        &shell.theme,
    )
    .on(shell.artifacts.comments.picking())
    .on_press(ARTIFACTS_PICK, move |_, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.artifacts.comments.toggle_picking();
            cx.notify();
        });
    });

    Some(button)
}

fn pin(shell: &Shell, number: usize) -> AnyElement {
    div()
        .flex_none()
        .min_w(px(f32::from(space::S16)))
        .px(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::POPUP)))
        .bg(rgb(shell.theme.color(Token::Primary).hex()))
        .text_color(rgb(shell.theme.color(Token::PrimaryInk).hex()))
        .typeset(text::LABEL)
        .child(number.to_string())
        .into_any_element()
}

/// The document drawn a block at a time, with a pin on each commented one. None when it is drawn whole.
pub(super) fn document(
    shell: &Shell,
    body: &str,
    cx: &Context<'_, Shell>,
    draw: impl Fn(usize, &str) -> AnyElement,
) -> Option<AnyElement> {
    let id = shown(shell)?;
    let comments = &shell.artifacts.comments;
    let (picking, held) = (comments.picking(), comments.of(&id));
    if !picking && held.is_empty() {
        return None;
    }
    let parts = blocks(body);
    let places: Vec<Option<usize>> = held.iter().map(|item| item.place(&parts)).collect();
    let rows = parts.iter().enumerate().map(|(index, block)| {
        let pins = places
            .iter()
            .enumerate()
            .filter(|(_, place)| **place == Some(index))
            .map(|(at, _)| pin(shell, at.saturating_add(1)));
        let selector = format!("artifact-block-{index}");
        let row = div()
            .id(gpui::SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex()
            .flex_row()
            .items_start()
            .gap(px(f32::from(space::S8)))
            .py(px(f32::from(space::S4)))
            .child(
                div()
                    .flex_none()
                    .w(px(f32::from(space::S24)))
                    .children(pins),
            )
            .child(div().flex_1().min_w_0().child(draw(index, block)));
        if !picking {
            return row.into_any_element();
        }
        let weak = cx.weak_entity();
        row.clickable(&shell.theme)
            .on_press(ARTIFACTS_BLOCK, move |_, window, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    take_keys(shell, window, cx);
                    open(shell, index);
                    cx.notify();
                });
            })
            .into_any_element()
    });

    Some(div().flex().flex_col().children(rows).into_any_element())
}

fn open(shell: &mut Shell, at: usize) {
    let Some(id) = shown(shell) else {
        return;
    };
    let Some(body) = shell.artifacts.model.text() else {
        return;
    };
    shell.artifacts.comments.open(&id, &blocks(body), at);
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .replace(char::is_control, " ")
}

fn entry(shell: &Shell, number: usize, item: &Comment, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let state = if item.sent {
        "With the agent"
    } else {
        "Not sent"
    };
    let selector = format!("artifact-comment-{number}");

    div()
        .id(gpui::SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex()
        .flex_row()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S4)))
        .clickable(&shell.theme)
        .on_press(ARTIFACTS_COMMENT, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                take_keys(shell, window, cx);
                edit(shell, number.saturating_sub(1));
                cx.notify();
            });
        })
        .child(pin(shell, number))
        .child(div().flex_1().min_w_0().child(item.body.clone()))
        .child(
            div()
                .flex_none()
                .text_color(rgb(shell.theme.color(Token::InkMuted).hex()))
                .child(state),
        )
        .into_any_element()
}

fn edit(shell: &mut Shell, index: usize) {
    if let Some(id) = shown(shell) {
        shell.artifacts.comments.reopen(&id, index);
    }
}

/// A press beside the agent takes the keyboard from whatever held it, so the comment can be typed.
fn take_keys(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.focus_top(false);
    shell.focus_turns(false);
    shell.diff_column.blur();
    shell.drawers.idle = shell.overlay.is_panel();
    window.focus(&shell.focus, cx);
}

fn draft(shell: &Shell, draft: &Draft) -> AnyElement {
    let muted = rgb(shell.theme.color(Token::InkMuted).hex());

    div()
        .debug_selector(|| "artifact-draft".to_owned())
        .px(px(f32::from(space::S12)))
        .py(px(f32::from(space::S8)))
        .border_t_1()
        .border_color(rgb(shell.theme.color(Token::Line).hex()))
        .child(
            div()
                .truncate()
                .text_color(muted)
                .child(format!("New comment on {}", first_line(&draft.quote))),
        )
        .child(div().child(format!("{}▏", draft.body)))
        .into_any_element()
}

/// The comments for the agent, under the document. None when there is nothing to say.
pub(super) fn panel(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let id = shown(shell)?;
    let comments = &shell.artifacts.comments;
    let (held, writing) = (comments.of(&id), comments.draft(&id));
    if !comments.picking() && held.is_empty() {
        return None;
    }
    let muted = rgb(shell.theme.color(Token::InkMuted).hex());
    let hint = (comments.picking() && writing.is_none()).then_some("Click a paragraph.");
    let unsent = comments.unsent(&id);
    let send = (unsent > 0).then(|| {
        let weak = cx.weak_entity();
        Button::new("artifacts-send", format!("Send {unsent}"), &shell.theme)
            .disabled(comments.sending())
            .on_press(ARTIFACTS_SEND, move |_, _, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    send(shell, cx);
                    cx.notify();
                });
            })
    });
    let rows = held
        .iter()
        .enumerate()
        .map(|(index, item)| entry(shell, index.saturating_add(1), item, cx));

    Some(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(rgb(shell.theme.color(Token::Line).hex()))
            .typeset(text::LABEL)
            .text_color(rgb(shell.theme.color(Token::Ink).hex()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(f32::from(space::S8)))
                    .px(px(f32::from(space::S12)))
                    .py(px(f32::from(space::S8)))
                    .child("Comments for the agent")
                    .child(div().flex_1().text_color(muted).children(hint))
                    .children(send),
            )
            .child(
                div()
                    .id("artifacts-comments")
                    .max_h(px(f32::from(size::USAGE_PANEL) / 2.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .children(writing.map(|writing| draft(shell, writing)))
            .into_any_element(),
    )
}

#[cfg(test)]
pub(in super::super) fn held(shell: &Shell) -> Vec<(String, bool)> {
    shown(shell).map_or_else(Vec::new, |id| {
        let held = shell.artifacts.comments.of(&id).iter();
        held.map(|item| (item.body.clone(), item.sent)).collect()
    })
}
