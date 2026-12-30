//! The box a comment of the pending GitHub review is written in, drawn in the strip.

use ob_gui_diff::{PrLines, Side, Typed, pending_only, type_into};

use super::{DiffPane, Pick, StripLine, tail};
use crate::keys::{Command, Effect, Event};
use ob_gui_api::Token;

#[derive(Debug)]
pub(super) struct CommentBox {
    at: PrLines,
    /// The pending comment being edited.
    id: Option<String>,
    body: String,
    saving: bool,
    failed: bool,
}

/// Opens the box on rows `from` to `to`, or moves the open one there, keeping what was typed.
pub(super) fn open_box(pane: &mut DiffPane, from: usize, to: usize, side: Option<Side>) {
    if pane
        .comment_box
        .as_ref()
        .is_some_and(|open| open.saving || open.id.is_some())
    {
        return;
    }
    if pane
        .reply
        .as_ref()
        .is_some_and(|reply| !reply.body.is_empty())
    {
        return;
    }
    let Some(at) = pane.state.pr_lines(from, to, side) else {
        return;
    };
    let body = pane
        .comment_box
        .take()
        .map_or_else(String::new, |open| open.body);
    pane.reply = None;
    pane.comment_box = Some(CommentBox {
        at,
        id: None,
        body,
        saving: false,
        failed: false,
    });
    pane.keep_in_view();
}

/// The box on the cursor's line, or on the selection.
pub(super) fn open_box_here(pane: &mut DiffPane, side: Option<Side>) {
    let cursor = pane.state.cursor();
    let (from, to) = pane.state.selection().unwrap_or((cursor, cursor));
    open_box(pane, from, to, side);
}

/// Edits or discards the pending comment under the cursor; false off a pending thread.
pub(super) fn ask_pending(pane: &mut DiffPane, command: Command) -> bool {
    let Some(at) = pane.state.thread_at_cursor() else {
        return false;
    };
    if !pane.commenting || !pending_only(&at.thread) {
        return false;
    }
    let thread = &at.thread;
    let Some(comment) = thread.comments.last() else {
        return true;
    };
    let line = thread.line.unwrap_or_default();
    if command == Command::Reply {
        pane.reply = None;
        pane.comment_box = Some(CommentBox {
            at: PrLines {
                repo: at.repo.clone(),
                path: thread.path.clone(),
                line,
                start: thread.start_line,
                start_left: thread.old,
                left: thread.old,
            },
            id: Some(comment.id.clone()),
            body: comment.body.clone(),
            saving: false,
            failed: false,
        });
    } else {
        let effect = Effect::PendingDiscard {
            about: at.repo.clone(),
            id: comment.id.clone(),
        };
        pane.effects.push(effect);
    }
    pane.keep_in_view();
    true
}

pub(super) fn write_box(pane: &mut DiffPane, name: &str, typed: Option<&str>) {
    let Some(open) = pane.comment_box.as_mut() else {
        return;
    };
    if open.saving {
        if name == "escape" {
            close_box(pane);
        }
        return;
    }
    match type_into(&mut open.body, name, typed) {
        Typed::Writing => {}
        Typed::Save => save_box(pane),
        Typed::Cancel => close_box(pane),
    }
    pane.keep_in_view();
}

pub(super) fn save_box(pane: &mut DiffPane) {
    let Some(open) = pane.comment_box.as_mut() else {
        return;
    };
    if open.saving || open.body.trim().is_empty() {
        return;
    }
    open.saving = true;
    open.failed = false;
    pane.effects.push(Effect::PendingSave {
        about: open.at.repo.clone(),
        path: open.at.path.clone(),
        line: open.at.line,
        start: open.at.start,
        start_left: open.at.start_left,
        left: open.at.left,
        id: open.id.clone(),
        body: open.body.clone(),
    });
}

pub(super) fn close_box(pane: &mut DiffPane) {
    pane.comment_box = None;
    pane.state.clear_selection();
    pane.keep_in_view();
}

pub(super) fn saved(pane: &mut DiffPane, accepted: bool) {
    let Some(open) = pane.comment_box.as_mut().filter(|open| open.saving) else {
        return;
    };
    if accepted {
        close_box(pane);
    } else {
        open.saving = false;
        open.failed = true;
    }
}

/// Offers to submit the pending review of the PR the cursor is in.
pub(super) fn submit_lines(pane: &DiffPane) -> Vec<StripLine> {
    let Some((about, count)) = to_submit(pane) else {
        return Vec::new();
    };
    let named = format!(
        "{count} pending comment{} on {about}",
        if count == 1 { "" } else { "s" }
    )
    .replace(char::is_control, " ");
    let offer = |text: &str, event| StripLine {
        token: Token::InkBright,
        text: text.to_owned(),
        pick: Some(Pick::Submit(event)),
    };
    vec![
        StripLine {
            token: Token::InkMuted,
            text: named,
            pick: None,
        },
        offer("Submit as comment", Event::Comment),
        offer("Submit and approve", Event::Approve),
        offer("Submit and request changes", Event::RequestChanges),
    ]
}

fn to_submit(pane: &DiffPane) -> Option<(String, usize)> {
    let file = pane.state.current_file()?;
    let mut before = 0_usize;
    let section = pane.state.repos().iter().find(|section| {
        before = before.saturating_add(section.files);
        file < before
    })?;
    let about = format!("{}#{}", section.name, section.head.as_ref()?.number);
    let count = pane.state.threads().pending(&about);
    (pane.commenting && count > 0).then_some((about, count))
}

pub(super) fn submit(pane: &mut DiffPane, event: Event) {
    if let Some((about, count)) = to_submit(pane) {
        pane.effects.push(Effect::PendingSubmit {
            about,
            event,
            count,
        });
    }
}

pub(super) fn box_lines(pane: &DiffPane) -> Option<Vec<StripLine>> {
    let open = pane.comment_box.as_ref()?;
    let line = |token, text| StripLine {
        token,
        text,
        pick: None,
    };
    let button = |text: &str, pick| StripLine {
        token: Token::InkBright,
        text: text.to_owned(),
        pick: Some(pick),
    };
    let PrLines {
        repo,
        path,
        line: end,
        start,
        start_left,
        left,
    } = &open.at;
    let removed = |old: bool| if old { "removed " } else { "" };
    let range = match *start {
        _ if *end == 0 => "an outdated line".to_owned(),
        None => format!("{}line {end}", removed(*left)),
        Some(start) if start_left == left => {
            format!("{}lines {start}\u{2013}{end}", removed(*left))
        }
        Some(start) => format!(
            "{}line {start} to {}line {end}",
            removed(*start_left),
            removed(*left)
        ),
    };
    let title = format!("Pending comment on {repo} {path} {range}").replace(char::is_control, " ");
    let mut lines = vec![
        line(Token::InkMuted, title),
        line(Token::InkBright, format!("> {}_", tail(&open.body))),
    ];
    if open.saving {
        lines.push(line(Token::InkMuted, "Saving\u{2026}".to_owned()));
    } else {
        if open.failed {
            lines.push(line(Token::InkMuted, "Not saved".to_owned()));
        }
        let save = if open.failed { "Retry" } else { "Save draft" };
        lines.push(button(save, Pick::SaveDraft));
        lines.push(button("Cancel", Pick::CancelDraft));
    }
    Some(lines)
}
