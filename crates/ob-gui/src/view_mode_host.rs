//! Cinema and Full over the window: which side has the room, the keys and buttons that ask, and Full's bar.

use gpui::{
    AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
    rgb,
};
use ob_gui_api::control_ids::{VIEW_CINEMA, VIEW_FULL, VIEW_NORMAL, VIEW_WINDOW};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, Modifiers, Token};

use super::popout_host::{self, Panel};
use super::{
    Cover, Overlay, Shell, artifacts_host, browser_host, content_host, feedback_host, inbox_host,
    proposals_side, requests_side, split_view,
};
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::controls::segmented_control::SegmentedControl;
use crate::diff_column::Placement;
use crate::lucide::Lucide;
use crate::screens::Screen;
use crate::sides::{Content, Side};
use crate::title_bar::TitleBar;
use crate::view_mode::{self, Enlarged, Mode};
use crate::workspace_card::{CardLook, one_line};

/// Whether the window draws `ws`'s sides, with nothing over them.
/// A mode asked in one workspace says nothing about another.
fn asked_in(shell: &Shell, ws: &str) -> Option<Enlarged> {
    let (at, held) = shell.diff.column.enlarged.as_ref()?;
    (at == ws).then_some(*held)
}

fn open(shell: &Shell, ws: &str) -> bool {
    matches!(shell.controller.screen(), Screen::Fleet | Screen::Armada)
        && shell.open_tab().is_none()
        && shell.layers.overlay == Overlay::None
        && shell.layers.cover == Cover::None
        && shell.full_diff().is_none()
        && shell.placement(ws) != Placement::Full
}

/// The side that has the room now, and how far. None draws the normal window.
pub(super) fn on(shell: &Shell, ws: &str) -> Option<(Side, Mode)> {
    let held = asked_in(shell, ws)?;
    let side = split_view::split_sides(shell)?.side_of(held.content)?;
    (open(shell, ws) && !split_view::peeks(shell, ws, side)).then_some((side, held.mode))
}

fn focused(shell: &Shell) -> Option<&str> {
    shell.controller.workspaces().focused()
}

/// The workspace and side that fill the window.
pub(super) fn full(shell: &Shell) -> Option<(String, Side)> {
    let ws = focused(shell)?;
    on(shell, ws)
        .filter(|(_, mode)| *mode == Mode::Full)
        .map(|(side, _)| (ws.to_owned(), side))
}

fn set(
    shell: &mut Shell,
    enlarged: Option<Enlarged>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    shell.diff.column.enlarged = focused(shell).map(str::to_owned).zip(enlarged);
    // the hidden side keeps no keyboard
    shell.diff.column.blur();
    shell.focus_top(false);
    shell.focus_turns(false);
    window.focus(&shell.window.focus, cx);
    cx.notify();
}

fn ask(
    shell: &mut Shell,
    content: Content,
    mode: Mode,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let enlarged = view_mode::asked(
        focused(shell).and_then(|ws| asked_in(shell, ws)),
        content,
        mode,
    );
    set(shell, enlarged, window, cx);
}

/// False when no mode is on screen.
pub(super) fn leave(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) -> bool {
    if focused(shell).and_then(|ws| on(shell, ws)).is_none() {
        return false;
    }
    set(shell, None, window, cx);
    true
}

fn keyed(shell: &Shell) -> Option<Content> {
    let ws = focused(shell)?;
    let sides = split_view::split_sides(shell)?;
    let free = open(shell, ws)
        && !shell.tops.focused
        && !shell.side_list_focused()
        && shell.diff_workspace().is_none();
    free.then(|| {
        view_mode::target(
            sides,
            &split_view::drawn_sides(shell, ws),
            focused(shell).and_then(|ws| asked_in(shell, ws)),
        )
    })
    .flatten()
}

/// Whether a mode shows the browser.
fn browsing(shell: &Shell) -> bool {
    focused(shell)
        .and_then(|ws| on(shell, ws))
        .is_some_and(|(side, _)| shell.diff.column.sides.of(side) == Content::Browser)
}

/// Shift-C, Shift-F, Esc and a mode's Ctrl-L, with the keyboard outside a terminal and a page.
pub(super) fn key(
    shell: &mut Shell,
    key: &Key,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if key.name == "escape" && key.modifiers == Modifiers::NONE {
        return leave(shell, window, cx);
    }
    if key.name == "l" && key.modifiers == Modifiers::CTRL && browsing(shell) {
        return browser_host::to_address(shell, window, cx);
    }
    let Some((mode, content)) = Mode::of_key(key).zip(keyed(shell)) else {
        return false;
    };
    ask(shell, content, mode, window, cx);
    true
}

/// The Cinema, Full and own-window buttons of a side that can have the room.
pub(super) fn buttons(shell: &Shell, side: Side, cx: &Context<'_, Shell>) -> Vec<AnyElement> {
    let content = shell.diff.column.sides.of(side);
    let offered = split_view::split_sides(shell).is_some()
        && focused(shell).is_some_and(|ws| open(shell, ws));
    let Some(panel) = Panel::of(content).filter(|_| offered) else {
        return Vec::new();
    };
    let weak = cx.weak_entity();
    let own_window = IconButton::new(
        "view-window",
        Lucide::AppWindow,
        "Move to its own window",
        &shell.launched.theme,
    )
    .on_press(VIEW_WINDOW, move |_, window, cx| {
        let _gone = weak.update(cx, |shell, cx| {
            popout_host::move_out(shell, panel, window, cx);
        });
    })
    .into_any_element();
    let now = view_mode::mode_of(focused(shell).and_then(|ws| asked_in(shell, ws)), content);
    [
        (
            "view-cinema",
            Lucide::Cinema,
            "Cinema: hide the agent",
            VIEW_CINEMA,
            Mode::Cinema,
        ),
        (
            "view-full",
            Lucide::Maximize,
            "Full: only a small bar stays",
            VIEW_FULL,
            Mode::Full,
        ),
    ]
    .map(|(id, icon, name, control, mode)| {
        let weak = cx.weak_entity();
        IconButton::new(id, icon, name, &shell.launched.theme)
            .on(now == mode)
            .on_press(control, move |_, window, cx| {
                let _gone = weak.update(cx, |shell, cx| ask(shell, content, mode, window, cx));
            })
            .into_any_element()
    })
    .into_iter()
    .chain([own_window])
    .collect()
}

fn pick_mode(shell: &Shell, content: Content, cx: &Context<'_, Shell>) -> SegmentedControl {
    let weak = cx.weak_entity();
    let now = view_mode::mode_of(focused(shell).and_then(|ws| asked_in(shell, ws)), content);
    let selected = Mode::ALL.iter().position(|&mode| mode == now).unwrap_or(0);
    SegmentedControl::new(
        "view-mode",
        Mode::ALL.map(Mode::label),
        selected,
        &shell.launched.theme,
    )
    .in_bar()
    .on_press(
        &[VIEW_NORMAL, VIEW_CINEMA, VIEW_FULL],
        move |index, window: &mut Window, cx: &mut App| {
            if let Some(&mode) = Mode::ALL.get(index) {
                let _gone = weak.update(cx, |shell, cx| ask(shell, content, mode, window, cx));
            }
        },
    )
}

/// The agent's state; a press shows the agent again.
fn agent(shell: &Shell, ws: &str, content: Content, cx: &Context<'_, Shell>) -> AnyElement {
    let card = shell
        .controller
        .workspaces()
        .cards()
        .iter()
        .find(|card| card.ws == ws);
    let detail = card.and_then(|card| card.face.detail.as_deref());
    let label = detail.map_or_else(
        || "Claude Code".to_owned(),
        |detail| format!("Claude Code · {}", one_line(detail)),
    );
    let weak = cx.weak_entity();
    let show = Button::new("view-agent", label, &shell.launched.theme)
        .variant(Variant::Ghost)
        .on_press(VIEW_NORMAL, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                ask(shell, content, Mode::Normal, window, cx);
            });
        });

    div()
        .flex()
        .flex_none()
        .max_w(gpui::relative(0.4))
        .overflow_hidden()
        .items_center()
        .gap(px(f32::from(space::S4)))
        .children(card.map(|card| CardLook::of(card).state_plate(&shell.launched.theme)))
        .child(show)
        .into_any_element()
}

/// The bar Full keeps: the agent's state, where the panel is, commenting and the mode.
pub(super) fn bar(shell: &Shell, ws: &str, side: Side, cx: &Context<'_, Shell>) -> TitleBar {
    let content = shell.diff.column.sides.of(side);
    let at = match content {
        Content::Browser => browser_host::address(shell, ws),
        Content::Claude
        | Content::Diff
        | Content::Shell
        | Content::Editor
        | Content::Turns
        | Content::Artifacts
        | Content::Findings
        | Content::Inbox
        | Content::Tasks
        | Content::Ci
        | Content::Requests
        | Content::Proposals
        | Content::Plan
        | Content::KeyChanges
        | Content::Feedback => artifacts_host::location(shell),
    };
    let comment = content
        .reads()
        .then(|| artifacts_host::comments_view::pick_button(shell, cx))
        .flatten();
    let row = div()
        .flex()
        .flex_1()
        .w_0()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(px(f32::from(space::S8)))
        .child(agent(shell, ws, content, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(shell.launched.theme.color(Token::InkMuted).hex()))
                .children(at.map(|at| one_line(&at))),
        )
        .children(comment)
        .child(pick_mode(shell, content, cx));

    TitleBar::new(Vec::new(), 0, &shell.launched.theme).focused(row)
}

/// The panel alone, under the bar.
pub(super) fn area(shell: &Shell, ws: &str, side: Side, cx: &Context<'_, Shell>) -> AnyElement {
    let panel = match shell.diff.column.sides.of(side) {
        Content::Browser => browser_host::area(shell, ws, cx),
        Content::Claude
        | Content::Diff
        | Content::Shell
        | Content::Editor
        | Content::Turns
        | Content::Findings
        | Content::Tasks
        | Content::KeyChanges
        | Content::Artifacts
        | Content::Plan => artifacts_host::area(shell, ws, cx),
        Content::Inbox => inbox_host::area(shell, ws, cx),
        Content::Feedback => feedback_host::area(shell, ws, cx),
        Content::Ci => content_host::ci(shell, cx),
        Content::Requests => requests_side::area(shell, cx),
        Content::Proposals => proposals_side::area(shell, cx),
    };

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(panel)
        .into_any_element()
}
