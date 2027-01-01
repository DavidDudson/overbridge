//! The approval of a waiting plan on its document: the buttons over the comments, `y`, and the reply.

use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{ARTIFACTS_APPROVE, ARTIFACTS_APPROVE_EDIT, ARTIFACTS_REJECT};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, Token};
use ob_gui_views::PlanAnswer;

use super::super::{PAD, Shell};
use crate::artifact_comments::{Id, approves};
use crate::controls::button::{Button, Variant};

/// The workspace and text of the document shown.
fn shown(shell: &Shell) -> Option<(&str, &str)> {
    let model = &shell.artifacts.model;

    model.row().map(|row| row.ws.as_str()).zip(model.text())
}

/// Whether the document shown is a plan that waits.
pub(super) fn waits(shell: &Shell) -> bool {
    shown(shell).is_some_and(|(ws, text)| shell.artifacts.plans.waits(ws, text))
}

/// A read of the requests view arrived.
pub(in super::super) fn requests_read(shell: &mut Shell, body: &str) -> bool {
    if shell.artifacts.plans.read(body).is_none() {
        return false;
    }
    let waiting = shell.artifacts.plans.waiting_in();
    shell.artifacts.model.set_plans_waiting(waiting);

    true
}

/// Shows a plan that waits, unless a waiting plan or a comment draft is on screen: swapping it would let a `y` on its
/// way approve a plan not read.
pub(super) fn show_waiting(shell: &mut Shell) {
    let drafting = shell.artifacts.model.row().is_some_and(|row| {
        let id = (row.ws.clone(), row.id.clone());

        shell.artifacts.comments.draft(&id).is_some()
    });
    if !drafting && !waits(shell) {
        shell.artifacts.model.pick_waiting_plan();
    }
}

/// `y` on a waiting plan: sends the comments not yet sent, else approves.
pub(super) fn key(shell: &mut Shell, id: &Id, key: &Key, cx: &Context<'_, Shell>) -> bool {
    if !approves(key) || !waits(shell) {
        return false;
    }
    if shell.artifacts.comments.unsent(id) > 0 {
        super::comments_view::send(shell, cx);
    } else {
        answer(shell, PlanAnswer::AskFirst, cx, |_, _| {});
    }

    true
}

/// Posts `answer` for the document shown; `done` hears whether obd took it.
pub(super) fn answer(
    shell: &mut Shell,
    answer: PlanAnswer,
    cx: &Context<'_, Shell>,
    done: fn(&mut Shell, bool),
) {
    let Some((ws, text)) = shown(shell).map(|(ws, text)| (ws.to_owned(), text.to_owned())) else {
        return;
    };
    let Some((request, reply)) = shell.artifacts.plans.answer(&ws, &text, answer) else {
        return;
    };
    let actions = Arc::clone(&shell.reach.tab_actions);
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move {
                actions.lock().map_or_else(
                    |_| Err("the action channel is broken".to_owned()),
                    |actions| actions.answer_prompt(&reply),
                )
            })
            .await;
        this.update(cx, |shell, cx| {
            settle(shell, &request, &sent);
            done(shell, sent.is_ok());
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

fn settle(shell: &mut Shell, request: &str, sent: &Result<(), String>) {
    shell.artifacts.plans.settle(request, sent.is_ok());
    if let Err(why) = sent {
        shell.report(format!("plan not answered: {why}"));
    }
}

fn press(
    what: PlanAnswer,
    cx: &Context<'_, Shell>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let weak = cx.weak_entity();

    move |_, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            answer(shell, what.clone(), cx, |_, _| {});
            cx.notify();
        });
    }
}

/// What the agent is told when a plan is rejected.
const REJECTED: &str = "I rejected this plan. Do not implement it; ask me what to change.";

/// The row under a plan: its approval buttons, a hint while comments are pending, or that it was approved. None for
/// any other document.
pub(super) fn bar(shell: &Shell, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let (ws, text) = shown(shell)?;
    let row = shell.artifacts.model.row()?;
    let id = (row.ws.clone(), row.id.clone());
    let muted = rgb(shell.launched.theme.color(Token::InkMuted).hex());
    let strip = || {
        div()
            .debug_selector(|| "artifact-plan".to_owned())
            .flex_none()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .p(px(PAD))
    };
    let waits = shell.artifacts.plans.waits(ws, text);
    if !waits && shell.artifacts.plans.approved(ws, text) {
        return Some(
            strip()
                .text_color(muted)
                .child("Plan approved")
                .into_any_element(),
        );
    }
    if !waits {
        return None;
    }
    if shell.artifacts.comments.unsent(&id) > 0 || shell.artifacts.comments.draft(&id).is_some() {
        return Some(
            strip()
                .text_color(muted)
                .child("Send your comments, or remove them, before approving.")
                .into_any_element(),
        );
    }
    let ask = Button::new(
        "artifacts-approve",
        "Approve, ask me first",
        &shell.launched.theme,
    )
    .variant(Variant::Primary)
    .on_press(ARTIFACTS_APPROVE, press(PlanAnswer::AskFirst, cx));
    let edit = Button::new(
        "artifacts-approve-edit",
        "Approve, edit freely",
        &shell.launched.theme,
    )
    .on_press(ARTIFACTS_APPROVE_EDIT, press(PlanAnswer::EditFreely, cx));

    let reject = Button::new("artifacts-reject", "Reject", &shell.launched.theme).on_press(
        ARTIFACTS_REJECT,
        press(PlanAnswer::Comments(REJECTED.to_owned()), cx),
    );

    Some(
        strip()
            .child(ask)
            .child(edit)
            .child(reject)
            .into_any_element(),
    )
}
