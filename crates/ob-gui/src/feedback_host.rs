//! The Feedback panel as a side across from the diff, so a picked row shows its code beside the list. A window too
//! narrow to split docks it in the diff's place.

use std::rc::Rc;

use gpui::{AnyElement, Context};
use ob_gui_views::{FetchError, ViewKey};
use ob_proto::gui::Feedback;

use super::{Overlay, Shell, docked_host, split_view};
use crate::docked::{Docked, Read};
use crate::feedback_panel;
use crate::feedback_panel_view::{self, OnRow};
use crate::sides::{Content, Side};

#[derive(Debug, Default)]
pub(super) struct FeedbackHost {
    read: Read<Feedback>,
    /// The row last picked, and its workspace.
    picked: Option<(String, String)>,
    /// The workspace last asked for, so a failed read is not asked again on every frame.
    asked: Option<String>,
}

fn drawn(shell: &Shell, ws: &str) -> Option<Side> {
    split_view::drawn_sides(shell, ws)
        .into_iter()
        .find(|&side| shell.diff_column.sides.of(side) == Content::Feedback)
}

/// Reads the view of the workspace the panel has just come up for. Changes arrive as events. Cheap when nothing changed.
pub(super) fn sync(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if docked_host::shown(shell) != Some(Docked::Feedback) && drawn(shell, &ws).is_none() {
        shell.feedback.asked = None;
        return;
    }
    if shell.feedback.asked.as_deref() == Some(&ws) {
        return;
    }
    shell.feedback.asked = Some(ws.clone());
    shell.read_view(ViewKey::Feedback(ws), cx);
}

/// Keeps a reply for the focused workspace; true when it changed what is drawn.
pub(super) fn apply(shell: &mut Shell, ws: &str, body: &Result<String, FetchError>) -> bool {
    if shell.controller.workspaces().focused() != Some(ws) {
        return false;
    }
    match docked_host::parsed(body) {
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
    let Some(sides) = split_view::split_sides(shell) else {
        docked_host::toggle(shell, Docked::Feedback, cx);
        sync(shell, cx);
        return;
    };
    let (sides, side) = drawn(shell, &ws).map_or_else(
        || {
            let sides = sides.with_feedback();
            (
                sides,
                sides.side_of(Content::Feedback).unwrap_or(Side::Left),
            )
        },
        |side| (sides.picked(side, sides.restored(None)), side),
    );
    shell.focus_turns(false);
    shell.focus_top(false);
    shell.overlay = Overlay::None;
    docked_host::hide(shell);
    split_view::set_sides(shell, sides, cx);
    shell.diff_column.reveal(side);
    shell.diff_column.blur();
    docked_host::return_keys(shell);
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
    // a docked panel is over the diff it points at
    docked_host::hide(shell);
    shell.show_code(ws, code, commits, cx);
    cx.notify();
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
    let asked = ws.to_owned();
    let on_row: OnRow = Rc::new(move |id, _, cx| {
        let _gone = weak.update(cx, |shell, cx| press(shell, &asked, id, cx));
    });

    feedback_panel_view::view(&model, &shell.theme, &on_row, hide)
}

/// The side's content, whose Hide gives the side back.
pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let hide = move |_: &mut gpui::Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, toggle);
    };

    element(shell, ws, hide, cx)
}
