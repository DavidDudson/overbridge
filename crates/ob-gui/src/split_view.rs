//! The two sides of the main split: what each draws, its picker and the chords that follow it.

use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window, div, px, rgb,
};
use ob_gui_api::Token;
use ob_gui_api::control_ids::{SPLIT_CONTENT, SPLIT_OPEN_EDITOR};
use ob_gui_api::metrics::space;
use ob_terminal_gpui::{PaneKind, session_id};

use super::{
    Overlay, PAD, Shell, artifacts_host, browser_host, changes_host, content_host, feedback_host,
    findings_glue, inbox_host, output_side, pending_side, proposals_side, requests_side, sdk_view,
    view_mode_host,
};
use crate::controls::button::Button;
use crate::controls::icon_button::IconButton;
use crate::diff_column::{Placement, Width};
use crate::layout::Shows;
use crate::lines_view;
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::sides::{Content, Side, Sides};
use crate::top_state::TurnsKeys;

#[derive(Default)]
pub(super) struct SideMenu {
    pub(super) open: Option<(Side, Dropped)>,
    /// The press that closes the menu reaches its button too.
    pub(super) was_open: bool,
}

/// None while the window shows one pane.
pub(super) fn split_sides(shell: &Shell) -> Option<Sides> {
    (shell.diff.column.width() == Width::Wide).then_some(shell.diff.column.sides)
}

pub(super) fn editor_runs(shell: &Shell, ws: &str) -> bool {
    shell.panes.top_editor(ws).is_some()
}

/// Whether an editor, or one opened from the diff, covers `side`.
pub(super) fn editor_covers(shell: &Shell, ws: &str, side: Side) -> bool {
    editor_runs(shell, ws)
        && split_sides(shell).is_some_and(|sides| sides.editor_host() == Some(side))
}

/// The sides of a wide split that are on screen: a hidden column leaves one.
pub(super) fn drawn_sides(shell: &Shell, ws: &str) -> Vec<Side> {
    match split_sides(shell) {
        None => single_side(shell, ws).into_iter().collect(),
        Some(_) if view_mode_host::on(shell, ws).is_some() => view_mode_host::on(shell, ws)
            .map(|(side, _)| side)
            .into_iter()
            .collect(),
        Some(_) if shell.right_only(ws) => vec![Side::Right],
        Some(_) if shell.placement(ws) == Placement::Column => vec![Side::Left, Side::Right],
        Some(_) => vec![Side::Left],
    }
}

/// The side a one-pane window draws in its terminal's place. An overlay, the full diff and a diff the
/// agent opened draw over it.
pub(super) fn single_side(shell: &Shell, ws: &str) -> Option<Side> {
    let covered = shell.layers.overlay != Overlay::None
        || shell.diff.over.peek.state.open(ws).is_some()
        || shell.placement(ws) == Placement::Full;
    shell
        .diff
        .column
        .single
        .filter(|_| shell.diff.column.width() == Width::Narrow && !covered)
        .and_then(|content| shell.diff.column.sides.side_of(content))
}

/// The side of the split that draws `content` itself, not under a followed diff or an editor.
pub(super) fn shows(shell: &Shell, ws: &str, content: Content) -> Option<Side> {
    drawn_sides(shell, ws).into_iter().find(|&side| {
        shell.diff.column.sides.of(side) == content
            && !peeks(shell, ws, side)
            && !editor_covers(shell, ws, side)
    })
}

pub(super) fn draws(shell: &Shell, ws: &str, content: Content) -> bool {
    drawn_sides(shell, ws)
        .into_iter()
        .any(|side| shell.diff.column.sides.of(side) == content)
}

/// Whether the turns are on screen: a side that shows them, or the single pane while they are asked for.
pub(super) fn turns_drawn(shell: &Shell) -> bool {
    let Some(top) = shell.tops.shown.as_ref() else {
        return false;
    };
    let ws = top.host.ws();
    shell.placement(ws) != Placement::Full
        && match split_sides(shell) {
            None => top.turns_keys == TurnsKeys::Held,
            Some(_) => draws(shell, ws, Content::Turns) && !turns_covered(shell, ws),
        }
}

fn turns_covered(shell: &Shell, ws: &str) -> bool {
    let side = shell.diff.column.sides.side_of(Content::Turns);
    side.is_some_and(|side| editor_covers(shell, ws, side))
}

/// Changes what the sides show, and keeps it.
pub(super) fn set_sides(shell: &mut Shell, sides: Sides, cx: &Context<'_, Shell>) {
    if sides != shell.diff.column.sides {
        shell.diff.column.sides = sides;
        shell.save_layout(cx);
    }
}

/// Whether a running editor is drawn: the single pane, or the side that hosts it.
pub(super) fn editor_on_screen(shell: &Shell, ws: &str) -> bool {
    editor_runs(shell, ws)
        && split_sides(shell).is_none_or(|sides| {
            sides
                .editor_host()
                .is_some_and(|host| drawn_sides(shell, ws).contains(&host))
        })
}

pub(super) fn make_room_for_editor(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(sides) = split_sides(shell) else {
        return;
    };
    let hosting = sides.hosting_editor();
    if hosting != sides {
        shell.diff.column.sides = hosting;
        shell.save_layout(cx);
    }
    if let Some(host) = hosting.editor_host() {
        shell.diff.column.reveal(host);
    }
}

/// An editor opened while the window showed one pane needs a side once it splits.
pub(super) fn host_running_editor(shell: &mut Shell, cx: &Context<'_, Shell>) {
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return;
    };
    if editor_runs(shell, &ws) {
        make_room_for_editor(shell, cx);
    }
}

/// The session a side draws, so its pane keeps repainting beside another.
fn side_session(shell: &Shell, ws: &str, side: Side) -> Option<String> {
    let content = shell.diff.column.sides.of(side);
    if peeks(shell, ws, side) {
        return None;
    }
    if editor_covers(shell, ws, side) {
        return shell.panes.top_editor(ws).cloned();
    }
    match content {
        Content::Claude => Some(session_id(ws, shell.kind_of(ws))),
        Content::Shell => Some(session_id(ws, PaneKind::Shell)),
        Content::Diff
        | Content::Browser
        | Content::Editor
        | Content::Turns
        | Content::Artifacts
        | Content::Findings
        | Content::Inbox
        | Content::Tasks
        | Content::KeyChanges
        | Content::Ci
        | Content::Requests
        | Content::Proposals
        | Content::Plan
        | Content::Feedback => None,
    }
}

/// Whether a followed diff panel takes this side.
pub(super) fn peeks(shell: &Shell, ws: &str, side: Side) -> bool {
    shell.diff.over.peek.state.open(ws).is_some() && side == shell.diff.column.sides.peek_side()
}

/// The sessions on screen, which keep repainting and are not evicted.
pub(super) fn sessions_shown(shell: &Shell, ws: &str) -> Vec<String> {
    if shell.placement(ws) == Placement::Full {
        return Vec::new();
    }
    if split_sides(shell).is_none() {
        if turns_drawn(shell) || single_side(shell, ws).is_some() {
            return Vec::new();
        }
        let editor = shell.panes.top_editor(ws).cloned();
        return vec![editor.unwrap_or_else(|| session_id(ws, shell.kind_of(ws)))];
    }
    drawn_sides(shell, ws)
        .into_iter()
        .filter_map(|side| side_session(shell, ws, side))
        .collect()
}

/// The terminals on screen, for attaching.
pub(super) fn terminals_shown(shell: &Shell, ws: &str) -> Vec<PaneKind> {
    if shell.placement(ws) == Placement::Full {
        return Vec::new();
    }
    if split_sides(shell).is_none() {
        let covered = turns_drawn(shell) || single_side(shell, ws).is_some();
        return (!editor_runs(shell, ws) && !covered)
            .then(|| shell.kind_of(ws))
            .into_iter()
            .collect();
    }
    drawn_sides(shell, ws)
        .into_iter()
        .filter(|&side| !editor_covers(shell, ws, side) && !peeks(shell, ws, side))
        .filter_map(|side| match shell.diff.column.sides.of(side) {
            Content::Claude => Some(shell.kind_of(ws)),
            Content::Shell => Some(PaneKind::Shell),
            Content::Diff
            | Content::Browser
            | Content::Editor
            | Content::Turns
            | Content::Artifacts
            | Content::Findings
            | Content::Inbox
            | Content::Tasks
            | Content::KeyChanges
            | Content::Ci
            | Content::Requests
            | Content::Proposals
            | Content::Plan
            | Content::Feedback => None,
        })
        .collect()
}

/// The terminal the keyboard goes to when no editor runs.
pub(super) fn tab_kind(shell: &Shell, ws: &str) -> Option<PaneKind> {
    if split_sides(shell).is_none() || draws(shell, ws, Content::Claude) {
        return Some(shell.kind_of(ws));
    }
    draws(shell, ws, Content::Shell).then_some(PaneKind::Shell)
}

/// False when no side shows a shell.
pub(super) fn focus_shell_side(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if !split_sides(shell).is_some_and(|sides| sides.shows(Content::Shell)) {
        return false;
    }
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return false;
    };
    shell.leave_orchestrator();
    if let Some(side) = shell.diff.column.sides.side_of(Content::Shell) {
        shell.diff.column.reveal(side);
    }
    shell.panes.terminals.ensure(&ws, PaneKind::Shell, cx);
    let id = session_id(&ws, PaneKind::Shell);
    if let Some(handle) = shell.panes.terminals.focus_handle(&id, cx) {
        window.focus(&handle, cx);
    }
    true
}

/// The diff chord while the diff is not the right-hand column. False leaves it to the column.
pub(super) fn diff_chord_on_sides(
    shell: &mut Shell,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let Some(sides) = split_sides(shell) else {
        return false;
    };
    let Some(ws) = shell.controller.workspaces().focused().map(str::to_owned) else {
        return false;
    };
    if shell.placement(&ws) == Placement::Full {
        return false;
    }
    // the diff is hidden under a mode: the chord shows it
    shell.diff.column.enlarged = None;
    match sides.side_of(Content::Diff) {
        Some(Side::Right) => return false,
        Some(Side::Left) if shell.diff.column.has_keyboard(&ws, Width::Wide) => {
            shell.diff.column.split.shows = Shows::Right;
            shell.diff.column.blur();
            shell.focus_tab(window, cx);
        }
        Some(Side::Left) => {
            shell.diff.column.reveal(Side::Left);
            shell.diff.column.focus(&ws);
            window.focus(&shell.window.focus, cx);
        }
        None => shell.toggle_full_diff(window, cx),
    }
    true
}

fn pick_content(
    shell: &mut Shell,
    side: Side,
    content: Content,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    shell.more.menu.sides.open = None;
    if content == Content::Diff {
        pending_side::dismiss(shell);
    }
    content_host::replacing(shell, side, content);
    shell.diff.column.sides = shell.diff.column.sides.picked(side, content);
    shell.diff.column.reveal(side);
    shell.diff.column.blur();
    shell.focus_turns(false);
    super::popout_host::sync(shell, cx);
    shell.save_layout(cx);
    match content {
        Content::Findings => findings_glue::take_keys(shell, window, cx),
        Content::Requests => {
            requests_side::opened(shell, cx);
            requests_side::take_keys(shell, window, cx);
        }
        Content::Proposals => {
            proposals_side::opened(shell, cx);
            proposals_side::take_keys(shell, window, cx);
        }
        Content::Claude
        | Content::Diff
        | Content::Browser
        | Content::Shell
        | Content::Editor
        | Content::Turns
        | Content::Artifacts
        | Content::Inbox
        | Content::Tasks
        | Content::Feedback
        | Content::KeyChanges
        | Content::Ci
        | Content::Plan => shell.focus_tab(window, cx),
    }
    cx.notify();
}

/// What the focused workspace's `side` draws, a pane in the diff's place included.
fn drawn_content(shell: &Shell, side: Side) -> Content {
    let focused = shell.controller.workspaces().focused();

    focused.map_or_else(
        || shell.diff.column.sides.of(side),
        |ws| pending_side::content_of(shell, ws, side),
    )
}

fn click_side(shell: &mut Shell, side: Side, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if std::mem::take(&mut shell.more.menu.sides.was_open) {
        cx.notify();
        return;
    }
    let shown = drawn_content(shell, side);
    let entries: Vec<Entry> = Content::ALL
        .into_iter()
        .map(|content| {
            let weak = cx.weak_entity();
            let item = Item::new(content.label())
                .checked(content == shown)
                .icon(content.icon());
            Entry::Item(item.on_press(content.control(), move |window, cx| {
                let _gone = weak.update(cx, |shell, cx| {
                    pick_content(shell, side, content, window, cx);
                });
            }))
        })
        .collect();
    let menu = Dropped::open(&entries, &shell.launched.theme, window, cx, |shell, cx| {
        shell.more.menu.sides.open = None;
        cx.notify();
    });
    shell.more.menu.sides.open = Some((side, menu));
    cx.notify();
}

/// The header button that shows a side's content and changes it.
pub(super) fn side_picker(shell: &Shell, side: Side, cx: &Context<'_, Shell>) -> AnyElement {
    let (id, menu_id) = match side {
        Side::Left => ("side-left", "side-left-picker"),
        Side::Right => ("side-right", "side-right-picker"),
    };
    let weak = cx.weak_entity();
    let press = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        let _gone = weak.update(cx, |shell, cx| click_side(shell, side, window, cx));
    };
    let content = drawn_content(shell, side);
    let button = IconButton::new(
        id,
        content.icon(),
        format!("{}: change what this side shows", content.label()),
        &shell.launched.theme,
    )
    .on_press(SPLIT_CONTENT, press);
    let pressed = cx.weak_entity();
    let open = shell
        .more
        .menu
        .sides
        .open
        .as_ref()
        .filter(|(open, _)| *open == side);

    div()
        .debug_selector(move || menu_id.to_owned())
        .flex_none()
        .capture_any_mouse_down(move |_, _, cx| {
            let _gone = pressed.update(cx, |shell, _| {
                shell.more.menu.sides.was_open = shell
                    .more
                    .menu
                    .sides
                    .open
                    .as_ref()
                    .is_some_and(|(open, _)| *open == side);
            });
        })
        .child(button)
        .children(open.map(|(_, menu)| menu.hanging(&shell.launched.theme)))
        .into_any_element()
}

fn terminal_content(shell: &mut Shell, ws: &str, id: &str, cx: &Context<'_, Shell>) -> AnyElement {
    if id == session_id(ws, PaneKind::Claude)
        && let Some(view) = sdk_view::area(shell, ws, cx)
    {
        return view;
    }
    match shell.panes.terminals.element(id) {
        Ok(view) => view,
        Err(message) => {
            lines_view::fault(&format!("{ws}: {message}"));
            shell.no_terminal(ws, id, cx)
        }
    }
}

fn no_editor(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.weak_entity();
    let ws = ws.to_owned();
    let open = Button::new("side-open-editor", "Open editor", &shell.launched.theme).on_press(
        SPLIT_OPEN_EDITOR,
        move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                let folder = shell.launched.root.join(&ws);
                shell.start_editor(&ws, (&folder, None), window, cx);
            });
        },
    );

    div()
        .p(px(PAD))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(f32::from(space::S8)))
        .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
        .child("No file open")
        .child(open)
        .into_any_element()
}

/// One side of the split, in its frame.
pub(super) fn side_pane(
    shell: &mut Shell,
    ws: &str,
    side: Side,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let content = pending_side::content_of(shell, ws, side);
    let panel = peeks(shell, ws, side);
    let editor = shell
        .panes
        .top_editor(ws)
        .filter(|_| editor_covers(shell, ws, side) || content == Content::Editor)
        .cloned();
    let diff = panel || (editor.is_none() && content == Content::Diff);
    let body = match (editor, content) {
        _ if diff => output_side::area(shell, ws, cx)
            .filter(|_| !panel)
            .or_else(|| shell.diff_content(ws, cx))
            .unwrap_or_else(|| div().into_any_element()),
        (Some(id), _) => terminal_content(shell, ws, &id, cx),
        (None, Content::Claude) => {
            let id = session_id(ws, shell.kind_of(ws));
            terminal_content(shell, ws, &id, cx)
        }
        (None, Content::Shell) => {
            let id = session_id(ws, PaneKind::Shell);
            terminal_content(shell, ws, &id, cx)
        }
        (None, Content::Browser) => browser_host::area(shell, ws, cx),
        (None, Content::Editor) => no_editor(shell, ws, cx),
        (None, Content::Turns) => shell.turns_content(ws, cx),
        (None, Content::Artifacts | Content::Plan) => artifacts_host::area(shell, ws, cx),
        (None, Content::Findings) => findings_glue::area(shell, cx),
        (None, Content::Inbox) => inbox_host::area(shell, ws, cx),
        (None, Content::Tasks) => content_host::tasks(shell, ws, cx),
        (None, Content::Ci) => content_host::ci(shell, cx),
        (None, Content::Requests) => requests_side::area(shell, cx),
        (None, Content::Proposals) => proposals_side::area(shell, cx),
        (None, Content::Feedback) => feedback_host::area(shell, ws, cx),
        (None, Content::KeyChanges) => changes_host::area(shell, ws, cx),
        (None, Content::Diff) => div().into_any_element(),
    };
    if content == Content::Turns && !diff {
        return turns_side(shell, ws, side, body, cx);
    }
    if !diff {
        let keyboard = content == Content::Browser && browser_host::has_keyboard(shell)
            || content == Content::Findings && findings_glue::focused(shell)
            || content == Content::Requests && requests_side::focused(shell)
            || content == Content::Proposals && proposals_side::focused(shell);
        return shell.framed_pane(ws, Some((side, keyboard)), body, cx);
    }
    let keyboard = shell
        .diff
        .column
        .has_keyboard(ws, shell.diff.column.width());
    let frame = shell.framed_pane(ws, Some((side, keyboard)), body, cx);
    let ws = ws.to_owned();
    div()
        .size_full()
        .capture_any_mouse_down(cx.listener(move |shell, _, window, cx| {
            shell.focus_top(false);
            shell.focus_turns(false);
            shell.diff.column.focus(&ws);
            window.focus(&shell.window.focus, cx);
            cx.notify();
        }))
        .child(frame)
        .into_any_element()
}

/// A click anywhere in the turns gives them the keyboard.
fn turns_side(
    shell: &mut Shell,
    ws: &str,
    side: Side,
    body: AnyElement,
    cx: &Context<'_, Shell>,
) -> AnyElement {
    let keyboard = shell.turns_focused();
    let frame = shell.framed_pane(ws, Some((side, keyboard)), body, cx);
    div()
        .size_full()
        .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
            shell.focus_top(false);
            shell.focus_turns(true);
            window.focus(&shell.window.focus, cx);
            cx.notify();
        }))
        .child(frame)
        .into_any_element()
}
