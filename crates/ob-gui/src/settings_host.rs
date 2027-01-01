//! The Settings screen's window side: what a press on it does, and `config.yml` in the editor.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement as _, ScrollHandle,
    Window,
};
use gpui_component::input::{InputEvent, InputState};
use ob_gui_views::StatePart;

use super::{Overlay, Shell};
use crate::layout::layout;
use crate::settings_view::{self, Act, Held, OnAct};
use crate::tabs::Tab;

const MANUAL: &str = "https://daviddudson.github.io/overbridge/docs/";

#[derive(Debug)]
pub(crate) struct State {
    page: ScrollHandle,
    file: ScrollHandle,
    find: Entity<InputState>,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<'_, Shell>) -> Self {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a setting"));
        cx.subscribe_in(
            &find,
            window,
            |shell, find, event, window, cx| match event {
                InputEvent::Change => {
                    let typed = find.read(cx).value();
                    shell.tabs.settings_pane().find(&typed);
                    shell.settings_screen.page = ScrollHandle::new();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => window.focus(&shell.window.focus, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )
        .detach();

        Self {
            page: ScrollHandle::new(),
            file: ScrollHandle::new(),
            find,
        }
    }
}

/// `/` puts the keyboard in the search field; true when it did.
pub(super) fn find_key(
    shell: &Shell,
    tab: Tab,
    key: &str,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    if tab != Tab::Settings || key != "/" {
        return false;
    }
    let field = shell.settings_screen.find.focus_handle(cx);
    window.focus(&field, cx);

    true
}

/// Escape ends the search, from the field or after Enter left it; true when it did.
pub(super) fn leave_find(
    shell: &mut Shell,
    keystroke: &gpui::Keystroke,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> bool {
    let in_field = shell
        .settings_screen
        .find
        .focus_handle(cx)
        .is_focused(window);
    let left_searching =
        shell.window.focus.is_focused(window) && shell.tabs.settings_shown().searching();
    if !open(shell) || !(in_field || left_searching) || keystroke.key != "escape" {
        return false;
    }
    shell.tabs.settings_pane().find("");
    show_typed(shell, window, cx);
    window.focus(&shell.window.focus, cx);
    cx.notify();

    true
}

/// Shows the pane's search in the field, which opening a page clears.
fn show_typed(shell: &Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let typed = shell.tabs.settings_shown().typed().to_owned();
    shell
        .settings_screen
        .find
        .update(cx, |field, cx| field.set_value(typed, window, cx));
}

pub(super) fn toggle(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.toggle_tab(Tab::Settings, window, cx);
    cx.notify();
}

pub(super) fn open(shell: &Shell) -> bool {
    shell.layers.overlay == Overlay::Tab(Tab::Settings)
}

pub(super) fn save(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    act(shell, Act::Save, window, cx);
}

fn act(shell: &mut Shell, asked: Act, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let pane = shell.tabs.settings_pane();

    let adding = asked == Act::AddRepo;

    match asked {
        Act::Page(id) => {
            pane.show(id);
            show_typed(shell, window, cx);
            shell.settings_screen.page = ScrollHandle::new();
            window.focus(&shell.window.focus, cx);
        }
        Act::Scope(repo) => {
            pane.show_scope(repo.as_deref());
            shell.settings_screen.page = ScrollHandle::new();
            window.focus(&shell.window.focus, cx);
        }
        Act::Set(key, value) => pane.set(key, value),
        Act::Type(key, text) => pane.type_text(key, &text),
        Act::Step(key, up) => pane.step(key, up),
        Act::Reset(key) => pane.reset(key),
        Act::ResetRole(keys) => keys.into_iter().for_each(|key| pane.reset(key)),
        Act::Label(row, text) => pane.set_state(row, StatePart::Label, Some(&text)),
        Act::State(row, part, value) => pane.set_state(row, part, value),
        Act::ResetState(row) => pane.reset_state(row),
        Act::ToggleButton(id) => pane.toggle_button(&id),
        Act::ToggleMod(name) => pane.toggle_mod(&name),
        Act::MoveButton(id, left) => pane.move_button(&id, left),
        Act::ResetPage => pane.reset_page(),
        Act::ResetAll => pane.reset_all(),
        Act::Discard => pane.discard(),
        Act::Repo(name) => pane.press_repo(&name),
        Act::ToggleAdd => pane.toggle_add(),
        Act::AddName(name) => pane.type_add(Some(&name), None),
        Act::AddUrl(url) => pane.type_add(None, Some(&url)),
        Act::Save | Act::AddRepo => {
            if adding {
                pane.add_repo();
            } else {
                pane.save();
            }
            if let Some((from, call)) = shell.tabs.take_call() {
                shell.post_tab_call(from, call, cx);
            }
        }
        Act::Open(line) => open_config(shell, line, window, cx),
        Act::Manual => cx.open_url(MANUAL),
    }
    cx.notify();
}

/// The editor belongs to a workspace, so one has to be focused.
fn open_config(
    shell: &mut Shell,
    line: Option<u32>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    let file = PathBuf::from(shell.tabs.settings_shown().file());
    let Some(workspace) = shell.controller.workspaces().focused().map(str::to_owned) else {
        shell.reports.notice = Some("Open a workspace first: the editor runs in one".to_owned());
        return;
    };
    shell.layers.overlay = Overlay::None;
    if !shell.start_editor(&workspace, (&file, line), window, cx) {
        shell.layers.overlay = Overlay::Tab(Tab::Settings);
    }
}

pub(super) fn area(shell: &Shell, window: &Window, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_act: OnAct = Rc::new(move |asked, window, cx| {
        let _gone = weak.update(cx, |shell, cx| act(shell, asked, window, cx));
    });
    let held = Held {
        page: &shell.settings_screen.page,
        file: &shell.settings_screen.file,
        find: &shell.settings_screen.find,
    };

    let window_width = f32::from(window.viewport_size().width);
    let sizes = layout(
        window_width,
        shell.launched.section.list_width,
        shell.controller.column_shown(),
    );

    settings_view::screen(
        shell.tabs.settings_shown(),
        &held,
        window_width - sizes.sidebar,
        &shell.launched.theme,
        &on_act,
    )
    .into_any_element()
}
