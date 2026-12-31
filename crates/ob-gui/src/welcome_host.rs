//! The welcome's window side: the page shown, and in `<root>/.overbridge/gui-welcome.json` that it was shown.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{AnyElement, Context, KeyDownEvent, Window};
use ob_gui_views::WelcomeFlow;
use serde::Serialize;

use super::{Cover, Overlay, Shell};
use crate::tabs::Tab;
use crate::welcome_view::{self, Act, OnAct};

#[derive(Serialize)]
struct Shown {
    shown: bool,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    flow: WelcomeFlow,
    /// None keeps nothing on disk.
    file: Option<PathBuf>,
    /// A new install: never shown, and no repo registered.
    due: bool,
}

impl State {
    /// A stub window and a test never read or write the real file.
    pub(crate) fn load(root: &Path, keep: bool) -> Self {
        let file = keep.then(|| root.join(".overbridge").join("gui-welcome.json"));
        let unseen = file.as_deref().filter(|file| !file.exists());
        // an upgrader stays exempt after removing their last repo
        let upgraded = unseen.is_some() && ob_config::has_repos(root);
        if let Some(file) = unseen.filter(|_| upgraded) {
            record(file);
        }
        let due = unseen.is_some() && !upgraded;

        Self {
            flow: WelcomeFlow::default(),
            file,
            due,
        }
    }

    /// Starts at the first page and records that the welcome was shown.
    fn shown(&mut self) {
        self.flow = WelcomeFlow::default();
        self.due = false;
        let Some(file) = &self.file else {
            return;
        };
        record(file);
    }
}

/// Shows the welcome on a new install.
pub(super) fn first_run(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if shell.welcome.due {
        open_tab(shell, window, cx);
    }
}

pub(super) fn open_tab(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    if !open(shell) {
        shell.toggle_tab(Tab::Welcome, window, cx);
    }
    cx.notify();
}

pub(super) fn opened(shell: &mut Shell) {
    shell.welcome.shown();
}

fn record(file: &Path) {
    // a new install has no meta folder yet
    let saved = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .map_err(|error| error.to_string())
        .and_then(|()| {
            ob_fs::write_json(file, &Shown { shown: true }).map_err(|error| error.to_string())
        });
    if let Err(error) = saved {
        log::warn!("welcome state not saved: {error}");
    }
}

pub(super) fn open(shell: &Shell) -> bool {
    shell.overlay == Overlay::Tab(Tab::Welcome)
}

/// Only a plain press on the welcome in sight is Next, so a held or covered Enter never closes it.
pub(super) fn takes_enter(shell: &Shell, event: &KeyDownEvent, window: &Window) -> bool {
    open(shell)
        && shell.focus.is_focused(window)
        && matches!(shell.cover, Cover::None)
        && !event.is_held
        && !event.keystroke.modifiers.modified()
        && event.keystroke.key == "enter"
}

/// Skip and the last page's Finish only close: neither changes a setting.
pub(super) fn act(shell: &mut Shell, asked: Act, window: &mut Window, cx: &mut Context<'_, Shell>) {
    let flow = shell.welcome.flow;
    let moved = match asked {
        Act::Skip => None,
        Act::Back => Some(flow.back()),
        Act::Next => flow.next(),
    };
    match moved {
        Some(flow) => shell.welcome.flow = flow,
        None => shell.toggle_tab(Tab::Welcome, window, cx),
    }
    cx.notify();
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_act: OnAct = Rc::new(move |asked, window, cx| {
        let _gone = weak.update(cx, |shell, cx| act(shell, asked, window, cx));
    });

    welcome_view::screen(shell.welcome.flow, &shell.theme, &on_act)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use std::time::Instant;

    use gpui::{AppContext as _, TestAppContext};
    use ob_gui_api::{Theme, Workspaces};

    use super::super::{Controller, Launch, Options, Settings, kit};
    use super::*;

    const REPOS: &str = "[repos.app]\nurl = \"git@example.com:acme/app.git\"\n";

    #[test]
    fn only_a_new_install_is_due_and_only_until_shown() {
        let fresh = tempfile::tempdir().expect("a root");
        let used = tempfile::tempdir().expect("a root");
        std::fs::write(used.path().join("repos.toml"), REPOS).expect("repos");
        let mut first = State::load(fresh.path(), true);
        let before = [
            first.due,
            State::load(used.path(), true).due,
            State::load(fresh.path(), false).due,
        ];
        first.shown();
        std::fs::remove_file(used.path().join("repos.toml")).expect("removes");

        assert_eq!(
            (
                before,
                State::load(fresh.path(), true).due,
                State::load(used.path(), true).due
            ),
            ([true, false, false], false, false)
        );
    }

    #[gpui::test]
    fn the_palette_reopens_the_welcome_after_enter_closes_it(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                    report_frames: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new());
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();

        let seen = ["ctrl-k", "enter", "ctrl-k"].map(|keys| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            if keys == "ctrl-k" {
                cx.simulate_input("@welcome");
                cx.simulate_keystrokes("enter");
                cx.run_until_parked();
            }
            shell.read_with(cx, |shell, _| open(shell))
        });

        assert_eq!(seen, [true, false, true]);
    }
}
