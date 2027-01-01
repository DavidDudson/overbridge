//! Picks the tasks, inbox, feedback, CI, requests and proposals on a side, draws the tasks and CI, and keeps the views read.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement as _, KeyDownEvent, Window};
use jiff::Timestamp;
use ob_gui_api::{Activity, Folds};
use ob_gui_views::{FetchError, ViewKey};
use ob_proto::gui::TaskStatus;

use super::{
    Cover, Overlay, Shell, feedback_host, header_host, inbox_host, panel_glue, pending_side,
    popout_host, proposals_side, requests_side, split_view,
};
use crate::chords::{is_toggle_inbox, is_toggle_proposals, is_toggle_requests, is_toggle_tasks};
use crate::ci_view::{self, OnFold, OnOpen};
use crate::diff_column::{Placement, Width};
use crate::sides::{Content, Side};
use crate::status_bar;
use crate::tasks_panel;
use crate::tasks_panel_view;
use crate::view_read::{Read, parsed};

#[derive(Debug, Default)]
pub(super) struct ContentReads {
    tasks: Read<TaskStatus>,
    /// The CI workflows opened or closed by hand.
    folds: Folds,
    /// What the CI side replaced, to put back when it closes.
    ci_replaced: Option<Content>,
    /// What was last asked for, so a failed read is not asked again on every frame.
    asked: (String, bool),
    /// The sides changed with no window at hand, so the keyboard goes to what is drawn next.
    return_keys: bool,
}

fn tasks_wanted(shell: &Shell, ws: &str) -> bool {
    split_view::shows(shell, ws, Content::Tasks).is_some()
}

/// The side with `content` on screen and nothing over it, or the diff's while `content` takes its place.
pub(super) fn on_screen(shell: &Shell, ws: &str, content: Content) -> Option<Side> {
    if pending_side::covering(shell, ws) == Some(content) {
        let sides = shell.diff.column.sides;
        return Some(sides.side_of(Content::Diff).unwrap_or(Side::Right));
    }
    picked_side(shell, ws, content)
}

/// The side the user gave `content`, on screen and nothing over it.
pub(super) fn picked_side(shell: &Shell, ws: &str, content: Content) -> Option<Side> {
    split_view::shows(shell, ws, content)
        .filter(|_| !shell.layers.overlay.covers() && shell.placement(ws) != Placement::Full)
}

/// Where the content that gives its side back when closed notes what it covered.
fn covered_by(shell: &mut Shell, content: Content) -> Option<&mut Option<Content>> {
    match () {
        () if content == Content::Ci => Some(&mut shell.contents.ci_replaced),
        () if content == Content::Requests => Some(&mut shell.asks.replaced),
        () if content == Content::Proposals => Some(&mut shell.changes.replaced),
        () => None,
    }
}

/// Notes what CI, the requests or the proposals are about to cover, so closing them can put it back.
pub(super) fn replacing(shell: &mut Shell, side: Side, content: Content) {
    let before = shell.diff.column.sides.of(side);
    if before != content
        && let Some(covered) = covered_by(shell, content)
    {
        *covered = Some(before);
    }
}

/// Gives the content's side back when it is on screen, else brings it up on one.
pub(super) fn toggle(shell: &mut Shell, content: Content, cx: &mut Context<'_, Shell>) {
    if pending_side::covers(shell, content) {
        pending_side::dismiss(shell);
        cx.notify();
        return;
    }
    match content {
        Content::Inbox => inbox_host::toggle(shell, cx),
        Content::Feedback => feedback_host::toggle(shell, cx),
        Content::Tasks => toggle_tasks(shell, cx),
        Content::Ci => {
            toggle_over(shell, Content::Ci, cx);
        }
        Content::Requests => {
            if toggle_over(shell, Content::Requests, cx) {
                requests_side::opened(shell, cx);
                shell.contents.return_keys = true;
            }
        }
        Content::Proposals => {
            if toggle_over(shell, Content::Proposals, cx) {
                proposals_side::opened(shell, cx);
                shell.contents.return_keys = true;
            }
        }
        Content::Claude
        | Content::Diff
        | Content::Browser
        | Content::Shell
        | Content::Editor
        | Content::Turns
        | Content::Artifacts
        | Content::Plan
        | Content::Findings
        | Content::KeyChanges => {}
    }
}

/// Brings the content up, leaving one already on screen where it is. It ends a Cinema or Full mode
/// and closes the gallery, so what was asked for is drawn.
pub(super) fn show(shell: &mut Shell, content: Content, cx: &mut Context<'_, Shell>) {
    shell.layers.cover = Cover::None;
    shell.diff.column.enlarged = None;
    let ws = shell.controller.workspaces().focused();
    if ws.is_some_and(|ws| on_screen(shell, ws, content).is_none()) {
        toggle(shell, content, cx);
    }
}

/// A one-pane window draws what was just picked; giving a side back shows its terminal.
pub(super) fn picked(shell: &mut Shell, content: Option<Content>) {
    let narrow = shell.diff.column.width() == Width::Narrow;
    shell.diff.column.single = content.filter(|_| narrow);
    // a narrow window moves the keyboard off a covered terminal itself
    shell.contents.return_keys = content.is_none() || !narrow;
}

/// Clears what would draw over a side about to show.
pub(super) fn uncover(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    if shell.diff.over.peek.state.open(ws).is_some() {
        panel_glue::close_panel(shell, cx);
    }
    shell.focus_turns(false);
    shell.focus_top(false);
    shell.layers.overlay = Overlay::None;
    shell.diff.column.close_full(ws);
    shell.diff.column.blur();
}

fn toggle_tasks(shell: &mut Shell, cx: &mut Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if on_screen(shell, &ws, Content::Tasks).is_some() {
        let sides = shell.diff.column.sides.without_tasks();
        split_view::set_sides(shell, sides, cx);
        picked(shell, None);
    } else {
        uncover(shell, &ws, cx);
        let before = shell.diff.column.sides;
        let sides = if split_view::editor_runs(shell, &ws) {
            before.with_tasks_beside_editor()
        } else {
            before.with_tasks()
        };
        let side = sides.side_of(Content::Tasks).unwrap_or(Side::Right);
        split_view::set_sides(shell, sides, cx);
        shell.diff.column.reveal(side);
        picked(shell, Some(Content::Tasks));
    }
    cx.notify();
}

/// Gives back what `content` covered, or brings it up over a side. True when it came up.
fn toggle_over(shell: &mut Shell, content: Content, cx: &mut Context<'_, Shell>) -> bool {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return false;
    };
    let sides = shell.diff.column.sides;
    let shown = on_screen(shell, &ws, content);
    if let Some(side) = shown {
        let before = covered_by(shell, content).and_then(Option::take);
        let back = sides.restored(popout_host::in_column(shell, before));
        split_view::set_sides(shell, sides.picked(side, back), cx);
        picked(shell, None);
    } else {
        uncover(shell, &ws, cx);
        let side = sides.side_of(content).unwrap_or_else(|| {
            sides
                .side_of(Content::Editor)
                .filter(|_| split_view::editor_runs(shell, &ws))
                .map_or_else(|| sides.beside_agent(), Side::across)
        });
        replacing(shell, side, content);
        split_view::set_sides(shell, sides.picked(side, content), cx);
        shell.diff.column.reveal(side);
        picked(shell, Some(content));
    }
    cx.notify();

    shown.is_none()
}

/// True when a content's chord matched.
pub(super) fn on_chord(
    shell: &mut Shell,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if let Some(content) = chord(event) {
        toggle(shell, content, cx);
    } else if is_toggle_requests(event) {
        requests_side::press(shell, window, cx);
    } else if is_toggle_proposals(event) {
        proposals_side::press(shell, window, cx);
    } else {
        return false;
    }

    true
}

/// The content a window chord toggles on a side.
fn chord(event: &KeyDownEvent) -> Option<Content> {
    match (is_toggle_tasks(event), is_toggle_inbox(event)) {
        (true, _) => Some(Content::Tasks),
        (false, true) => Some(Content::Inbox),
        (false, false) => None,
    }
}

pub(super) fn settle_keyboard(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut shell.contents.return_keys) {
        shell.focus_pane(window, cx);
    }
}

fn read(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    let wanted = tasks_wanted(shell, &ws);
    shell.contents.asked = (ws.clone(), wanted);
    if wanted {
        shell.read_view(ViewKey::Tasks(ws), cx);
    }
}

/// Reads for a side that has just come up or moved to another workspace. Changes arrive as events.
pub(super) fn follow(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let ws = shell.controller.workspaces().focused();
    if ws.is_some_and(|ws| {
        shell.contents.asked.0 != ws || shell.contents.asked.1 != tasks_wanted(shell, ws)
    }) {
        read(shell, cx);
    }
}

/// Keeps a reply for the focused workspace's side and redraws when it changed.
pub(super) fn apply(
    shell: &mut Shell,
    key: &ViewKey,
    body: &Result<String, FetchError>,
    cx: &mut Context<'_, Shell>,
) {
    let (ViewKey::Tasks(ws) | ViewKey::Inbox(ws) | ViewKey::Feedback(ws)) = key else {
        return;
    };
    let changed = match () {
        () if matches!(key, ViewKey::Inbox(_)) => inbox_host::apply(shell, ws, body),
        () if matches!(key, ViewKey::Feedback(_)) => feedback_host::apply(shell, ws, body),
        () => tasks_read(shell, ws, body),
    };
    if changed {
        cx.notify();
    }
}

/// Keeps the tasks of the focused workspace while they are shown.
fn tasks_read(shell: &mut Shell, ws: &str, body: &Result<String, FetchError>) -> bool {
    if !tasks_wanted(shell, ws) || shell.controller.workspaces().focused() != Some(ws) {
        return false;
    }
    match parsed(body) {
        Ok(status) => shell.contents.tasks.keep(ws, status),
        Err(why) => {
            shell.report(why);
            true
        }
    }
}

/// What a one-pane window draws in its terminal's place.
pub(super) fn single(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let side = split_view::single_side(shell, ws)?;
    Some(match shell.diff.column.sides.of(side) {
        Content::Inbox => inbox_host::area(shell, ws, cx),
        Content::Feedback => feedback_host::area(shell, ws, cx),
        Content::Ci => ci(shell, cx),
        Content::Requests => requests_side::area(shell, cx),
        Content::Proposals => proposals_side::area(shell, cx),
        Content::Tasks => tasks(shell, ws, cx),
        Content::Claude
        | Content::Diff
        | Content::Browser
        | Content::Shell
        | Content::Editor
        | Content::Turns
        | Content::Artifacts
        | Content::Plan
        | Content::Findings
        | Content::KeyChanges => return None,
    })
}

/// The CI of the focused workspace's PR, whose Hide gives the side back.
pub(super) fn ci(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let hide = move |_: &mut Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, |shell, cx| {
            toggle(shell, Content::Ci, cx);
        });
    };
    let header = shell
        .tops
        .shown
        .as_ref()
        .is_some_and(|top| top.host.loaded())
        .then(|| header_host::header(shell));
    let weak = cx.weak_entity();
    let on_fold: OnFold = Rc::new(move |scope, workflow, open, _, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            shell.contents.folds.set(scope, workflow, open);
            cx.notify();
        });
    });
    let on_open: OnOpen = Rc::new(|url, _, cx| cx.open_url(&url));

    ci_view::panel(
        &ci_view::body(header.as_ref()),
        (&shell.contents.folds, &on_fold, &on_open),
        status_bar::epoch_ms(),
        &shell.launched.theme,
        hide,
    )
}

fn task_list(
    shell: &Shell,
    ws: &str,
    hide: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let cards = shell.controller.workspaces().cards();
    let activity = cards
        .iter()
        .find(|card| card.ws == ws)
        .map_or(Activity::Away, |card| card.activity);
    let model = tasks_panel::panel(shell.contents.tasks.of(ws), activity, Timestamp::now());

    tasks_panel_view::view(&model, &shell.launched.theme, hide).into_any_element()
}

/// The tasks, whose Hide gives the side back.
pub(super) fn tasks(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let hide = move |_: &mut Window, cx: &mut gpui::App| {
        let _gone = weak.update(cx, |shell, cx| {
            toggle(shell, Content::Tasks, cx);
        });
    };

    task_list(shell, ws, hide)
}
