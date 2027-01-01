//! The Key changes side: it reads the diff's marks and takes a picked row to its code.

use gpui::{AnyElement, Context};
use ob_gui_diff::CodeRef;

use super::Shell;
use crate::key_changes;
use crate::key_changes_view;
use crate::sides::Content;

/// The focused workspace while its key changes are on a side, whose diff must then be read.
pub(super) fn wanted(shell: &Shell) -> Option<String> {
    let ws = shell.controller.workspaces().focused()?;
    super::split_view::draws(shell, ws, Content::KeyChanges).then(|| ws.to_owned())
}

pub(super) fn area(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let failed = shell.diff.error.as_ref().is_some_and(|(at, _)| at == ws);
    let empty = if failed {
        key_changes::UNREAD
    } else if !shell.diff.diffs.has(ws) || shell.diff.column.loading(ws) {
        key_changes::READING
    } else {
        key_changes::NONE
    };
    let panel = key_changes::panel(shell.diff.diffs.risks(ws), empty);
    let weak = cx.weak_entity();
    let ws = ws.to_owned();

    key_changes_view::view(
        panel,
        &shell.launched.theme,
        move |code: &CodeRef, _, cx| {
            let _gone = weak.update(cx, |shell, cx| pick(shell, &ws, code.clone(), cx));
        },
    )
}

/// Puts the diff beside the list, never over it, then asks it for the code.
fn pick(shell: &mut Shell, ws: &str, code: CodeRef, cx: &mut Context<'_, Shell>) {
    let sides = shell.diff.column.sides;
    if let Some(list) = sides.side_of(Content::KeyChanges) {
        let diff = sides
            .side_of(Content::Diff)
            .unwrap_or_else(|| list.across());
        shell.diff.column.reveal(diff);
        super::split_view::set_sides(shell, sides.picked(diff, Content::Diff), cx);
    }
    shell.show_code(ws, code, None, cx);
    cx.notify();
}
