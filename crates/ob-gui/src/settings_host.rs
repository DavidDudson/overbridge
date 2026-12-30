//! The Settings screen's window side: what a press on it does, and `config.yml` in the editor.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement as _, ScrollHandle, Window};
use ob_gui_views::StatePart;

use super::{Overlay, Shell};
use crate::layout::layout;
use crate::settings_view::{self, Act, OnAct, Scrolls};
use crate::tabs::Tab;

#[derive(Debug, Default)]
pub(crate) struct State {
    page: ScrollHandle,
    file: ScrollHandle,
}

pub(super) fn toggle(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.toggle_tab(Tab::Settings, window, cx);
    cx.notify();
}

pub(super) fn open(shell: &Shell) -> bool {
    shell.overlay == Overlay::Tab(Tab::Settings)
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
            shell.settings_screen.page = ScrollHandle::new();
            window.focus(&shell.focus, cx);
        }
        Act::Scope(repo) => {
            pane.show_scope(repo.as_deref());
            shell.settings_screen.page = ScrollHandle::new();
            window.focus(&shell.focus, cx);
        }
        Act::Set(key, value) => pane.set(key, value),
        Act::Type(key, text) => pane.type_text(key, &text),
        Act::Step(key, up) => pane.step(key, up),
        Act::Reset(key) => pane.reset(key),
        Act::Label(row, text) => pane.set_state(row, StatePart::Label, Some(&text)),
        Act::State(row, part, value) => pane.set_state(row, part, value),
        Act::ResetState(row) => pane.reset_state(row),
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
        shell.notice = Some("Open a workspace first: the editor runs in one".to_owned());
        return;
    };
    shell.overlay = Overlay::None;
    if !shell.start_editor(&workspace, (&file, line), window, cx) {
        shell.overlay = Overlay::Tab(Tab::Settings);
    }
}

pub(super) fn area(shell: &Shell, window: &Window, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_act: OnAct = Rc::new(move |asked, window, cx| {
        let _gone = weak.update(cx, |shell, cx| act(shell, asked, window, cx));
    });
    let scrolls = Scrolls {
        page: &shell.settings_screen.page,
        file: &shell.settings_screen.file,
    };

    let window_width = f32::from(window.viewport_size().width);
    let sizes = layout(
        window_width,
        shell.section.list_width,
        shell.controller.column_shown(),
    );

    settings_view::screen(
        shell.tabs.settings_shown(),
        &scrolls,
        window_width - sizes.sidebar,
        &shell.theme,
        &on_act,
    )
    .into_any_element()
}
