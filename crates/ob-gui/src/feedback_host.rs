//! The Feedback panel as a side across from the diff, so a picked row shows its code beside the list. A window too
//! narrow to split draws it in the pane's place.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{AnyElement, Context};
use ob_gui_views::{FetchError, ViewKey, finding_decide_call};
use ob_proto::gui::Feedback;

use super::{Shell, content_host, split_view};
use crate::feedback_panel::{self, Decide};
use crate::feedback_panel_view::{self, OnDecide, OnRow};
use crate::sides::{Content, Side, Sides};
use crate::view_read::{Read, parsed};

#[derive(Debug, Default)]
pub(super) struct FeedbackHost {
    read: Read<Feedback>,
    /// The row last picked, and its workspace.
    picked: Option<(String, String)>,
    /// The workspace last asked for, so a failed read is not asked again on every frame.
    asked: Option<String>,
    /// The findings, by workspace and id, with a decision on its way, and the last one pressed meanwhile.
    sending: BTreeMap<(String, String), Option<Decide>>,
    /// The sides before the panel opened, to put back when it closes.
    replaced: Option<Sides>,
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| shell.diff.column.sides.of(side) == Content::Feedback)
}

/// Reads the view of the workspace the panel has just come up for. Changes arrive as events. Cheap when nothing changed.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if drawn(shell, &ws).is_none() {
        shell.feedback.asked = None;
        return;
    }
    if shell.feedback.asked.as_deref() == Some(&ws) {
        return;
    }
    shell.feedback.asked = Some(ws.clone());
    shell.read_view(ViewKey::Feedback(ws), cx);
}

/// Reads again when the panel's workspace changed, or on an empty `ws`, meaning any may have. A closed panel
/// reads when it next comes up.
pub(super) fn stale(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) {
    let asked = shell.feedback.asked.clone();

    if let Some(asked) = asked.filter(|asked| ws.is_empty() || asked == ws) {
        shell.read_view(ViewKey::Feedback(asked), cx);
    }
}

/// Whether the panel still shows what `key` reads.
pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    matches!(key, ViewKey::Feedback(ws) if shell.feedback.asked.as_deref() == Some(ws.as_str()))
}

/// Keeps a reply for the focused workspace; true when it changed what is drawn.
pub(super) fn apply(shell: &mut Shell, ws: &str, body: &Result<String, FetchError>) -> bool {
    if shell.controller.workspaces().focused() != Some(ws) {
        return false;
    }
    match parsed(body) {
        Ok(feedback) => shell.feedback.read.keep(ws, feedback),
        Err(why) => {
            shell.report(why);
            true
        }
    }
}

/// Shows the findings across from the diff, and from there gives the side back.
pub(super) fn toggle(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let sides = shell.diff.column.sides;
    let shown = drawn(shell, &ws);
    let (sides, side) = if let Some(side) = shown {
        (sides.without_feedback(shell.feedback.replaced.take()), side)
    } else {
        // a panel already on a hidden side keeps what it replaced
        if !sides.shows(Content::Feedback) {
            shell.feedback.replaced = Some(sides);
        }
        let sides = if split_view::editor_runs(shell, &ws) {
            sides.with_feedback_beside_editor()
        } else {
            sides.with_feedback()
        };
        (
            sides,
            sides.side_of(Content::Feedback).unwrap_or(Side::Left),
        )
    };
    content_host::uncover(shell, &ws, cx);
    split_view::set_sides(shell, sides, cx);
    shell.diff.column.reveal(side);
    content_host::picked(shell, shown.is_none().then_some(Content::Feedback));
    sync(shell, cx);
    cx.notify();
}

fn press(shell: &mut Shell, ws: &str, id: &str, cx: &mut Context<'_, Shell>) {
    let Some(item) = shell
        .feedback
        .read
        .of(ws)
        .and_then(|feedback| feedback.items.iter().find(|item| item.id == id))
    else {
        return;
    };
    let (code, commits) = feedback_panel::code(item);
    shell.feedback.picked = Some((ws.to_owned(), id.to_owned()));
    // a one-pane window draws the list over the diff it points at
    shell.diff.column.single = None;
    // a side picked from the diff's menu leaves no diff beside the list
    let lost = split_view::split_sides(shell).filter(|sides| !sides.shows(Content::Diff));
    if let Some(sides) = lost.filter(|_| !split_view::editor_runs(shell, ws)) {
        split_view::set_sides(shell, sides.with_feedback(), cx);
    }
    shell.show_code(ws, code, commits, cx);
    cx.notify();
}

/// Posts the person's decision; the panel reads again when the findings change.
pub(super) fn decide(
    shell: &mut Shell,
    ws: &str,
    id: &str,
    offer: Decide,
    cx: &mut Context<'_, Shell>,
) {
    // two sends for one finding could land out of press order
    if let Some(next) = shell
        .feedback
        .sending
        .get_mut(&(ws.to_owned(), id.to_owned()))
    {
        *next = Some(offer);
        return;
    }
    let call = finding_decide_call(ws, id, offer.outcome());
    let prepared = shell
        .reach
        .tab_actions
        .lock()
        .map_err(|_poisoned| "another action is stuck".to_owned())
        .and_then(|mut actions| actions.prepare(&call));
    let pending = match prepared {
        Ok(pending) => pending,
        Err(why) => {
            shell.report(why);
            cx.notify();
            return;
        }
    };
    let finding = (ws.to_owned(), id.to_owned());
    shell.feedback.sending.insert(finding.clone(), None);
    cx.spawn(async move |this, cx| {
        let sent = cx
            .background_executor()
            .spawn(async move { pending.send() })
            .await;
        this.update(cx, |shell, cx| landed(shell, &finding, sent.err(), cx))
            .unwrap_or_default();
    })
    .detach();
}

/// The decision's send ended, so the finding takes another.
fn landed(
    shell: &mut Shell,
    finding: &(String, String),
    failed: Option<String>,
    cx: &mut Context<'_, Shell>,
) {
    let next = shell.feedback.sending.remove(finding).flatten();
    if let Some(why) = failed {
        shell.report(why);
        cx.notify();
    }
    if let Some(offer) = next {
        let (ws, id) = finding;
        decide(shell, ws, id, offer, cx);
    }
}

pub(super) fn element(
    shell: &Shell,
    ws: &str,
    hide: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let picked = shell
        .feedback
        .picked
        .as_ref()
        .filter(|(of, _)| of == ws)
        .map(|(_, id)| id.as_str());
    let model = feedback_panel::panel(shell.feedback.read.of(ws), picked);
    let weak = cx.weak_entity();
    let deciding = weak.clone();
    let decided = ws.to_owned();
    let on_decide: OnDecide = Rc::new(move |id, offer, _, cx| {
        let _gone = deciding.update(cx, |shell, cx| decide(shell, &decided, id, offer, cx));
    });
    let asked = ws.to_owned();
    let on_row: OnRow = Rc::new(move |id, _, cx| {
        let _gone = weak.update(cx, |shell, cx| press(shell, &asked, id, cx));
    });

    feedback_panel_view::view(&model, &shell.launched.theme, &on_row, &on_decide, hide)
}

/// The side's content, whose Hide gives the side back.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let hide = move |_: &mut gpui::Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, toggle);
    };

    element(shell, ws, hide, cx)
}
