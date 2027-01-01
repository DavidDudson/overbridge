//! The welcome's window side: the page shown, the settings it saves, and in `<root>/.overbridge/gui-welcome.json` that it
//! was shown.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, Context, KeyDownEvent, Window};
use ob_gui_views::{
    ActionCall, AutomationPicks, ProfileChoice, ReviewPicks, WelcomeFlow, WelcomePage,
    automation_changes, automation_view, profile_changes, profile_view, review_changes,
    review_view,
};
use serde::Serialize;

use super::{Cover, Overlay, Shell};
use crate::actions;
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
    /// The profile picked; none takes the preselected one.
    picked: Option<ProfileChoice>,
    automation: AutomationPicks,
    /// The review page's segments pressed and not yet saved.
    review: ReviewPicks,
    /// A page's save is in flight.
    saving: bool,
    /// Finishing opens Settings.
    then_settings: bool,
}

impl State {
    /// A profile writes the review page's keys, so an earlier press there would undo it.
    fn pick(&mut self, choice: ProfileChoice) {
        self.picked = Some(choice);
        self.review = ReviewPicks::default();
        self.automation = AutomationPicks::default();
    }

    /// Keeps the review page's presses: going Back and Next saves the same profile again.
    const fn save_done(&mut self) {
        self.saving = false;
        // worked out again from what is saved, so coming back never undoes a later change
        self.picked = None;
    }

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
            picked: None,
            automation: AutomationPicks::default(),
            review: ReviewPicks::default(),
            saving: false,
            then_settings: false,
        }
    }

    /// Starts at the first page and records that the welcome was shown.
    fn shown(&mut self) {
        self.flow = WelcomeFlow::default();
        self.picked = None;
        self.automation = AutomationPicks::default();
        self.review = ReviewPicks::default();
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
    shell.layers.overlay == Overlay::Tab(Tab::Welcome)
}

/// Only a plain press on the welcome in sight is Next, so a held or covered Enter never closes it.
pub(super) fn takes_enter(shell: &Shell, event: &KeyDownEvent, window: &Window) -> bool {
    open(shell)
        && shell.window.focus.is_focused(window)
        && matches!(shell.layers.cover, Cover::None)
        && !event.is_held
        && !event.keystroke.modifiers.modified()
        && event.keystroke.key == "enter"
}

/// Skip and Finish close. Only Next and Finish save, and only what their page shows.
pub(super) fn act(shell: &mut Shell, asked: Act, window: &mut Window, cx: &mut Context<'_, Shell>) {
    // the save decides where the flow goes next
    if shell.welcome.saving && asked != Act::Skip {
        return;
    }
    match asked {
        Act::Skip => shell.toggle_tab(Tab::Welcome, window, cx),
        Act::Back => shell.welcome.flow = shell.welcome.flow.back(),
        Act::Pick(choice) => shell.welcome.pick(choice),
        Act::Set(key, segment) => {
            shell.welcome.review = std::mem::take(&mut shell.welcome.review).with(key, segment);
        }
        Act::Automation(key, choice) => {
            shell.welcome.automation = shell.welcome.automation.with(key, choice);
        }
        Act::Next | Act::Settings => {
            shell.welcome.then_settings = asked == Act::Settings;
            match batch(shell) {
                Some(call) => save(shell, call, window, cx),
                None => advance(shell, window, cx),
            }
        }
    }
    cx.notify();
}

/// What leaving this page saves.
fn batch(shell: &Shell) -> Option<ActionCall> {
    let page = shell.welcome.flow.page()?;
    let settings = shell.tabs.settings_shown().model()?;
    let changes = match page {
        WelcomePage::Features => None,
        WelcomePage::Profile => profile_changes(settings, shell.welcome.picked),
        WelcomePage::Review => review_changes(settings, &shell.welcome.review),
        WelcomePage::Automation => automation_changes(settings, shell.welcome.automation),
    }?;

    Some(ActionCall::settings_save(&changes))
}

fn advance(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    match shell.welcome.flow.next() {
        Some(flow) => shell.welcome.flow = flow,
        None if shell.welcome.then_settings => shell.toggle_tab(Tab::Settings, window, cx),
        None => shell.toggle_tab(Tab::Welcome, window, cx),
    }
}

fn save(shell: &mut Shell, call: ActionCall, window: &Window, cx: &Context<'_, Shell>) {
    shell.welcome.saving = true;
    let actions = Arc::clone(&shell.reach.tab_actions);
    cx.spawn_in(window, async move |this, cx| {
        let result = cx
            .background_executor()
            .spawn(async move { actions::run_off_thread(&actions, &call) })
            .await;
        let _gone = this.update_in(cx, |shell, window, cx| saved(shell, result, window, cx));
    })
    .detach();
}

/// A refused save keeps the page, so the choice can be made again.
fn saved(
    shell: &mut Shell,
    result: Result<String, String>,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) {
    if let Err(why) = result {
        shell.welcome.saving = false;
        shell.report(why);
    } else {
        shell.welcome.save_done();
        if open(shell) {
            shell.reread_open(Tab::Welcome, cx);
            advance(shell, window, cx);
        }
    }
    cx.notify();
}

pub(super) fn area(shell: &Shell, cx: &Context<'_, Shell>) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_act: OnAct = Rc::new(move |asked, window, cx| {
        let _gone = weak.update(cx, |shell, cx| act(shell, asked, window, cx));
    });

    let read =
        shell
            .tabs
            .settings_shown()
            .model()
            .map_or_else(welcome_view::Read::default, |settings| welcome_view::Read {
                profile: Some(profile_view(settings, shell.welcome.picked)),
                review: Some(review_view(settings, &shell.welcome.review)),
                automation: Some(automation_view(settings, shell.welcome.automation)),
            });

    welcome_view::screen(shell.welcome.flow, &read, &shell.launched.theme, &on_act)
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

    #[test]
    fn a_review_press_outlives_a_save_until_a_profile_is_picked() {
        let pressed = ReviewPicks::default().with("defaults.agent.approvals.docs", 0);
        let mut state = State {
            review: pressed.clone(),
            ..State::default()
        };
        state.save_done();
        let saved = state.review.clone();
        state.pick(ProfileChoice::Keep);

        assert_eq!((saved, state.review), (pressed, ReviewPicks::default()));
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

        let seen = ["ctrl-k", "enter", "enter", "enter", "enter", "ctrl-k"].map(|keys| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            if keys == "ctrl-k" {
                cx.simulate_input("@welcome");
                cx.simulate_keystrokes("enter");
                cx.run_until_parked();
            }
            shell.read_with(cx, |shell, _| open(shell))
        });

        assert_eq!(seen, [true, true, true, true, false, true]);

        cx.simulate_keystrokes("enter enter enter");
        cx.run_until_parked();
        shell.update_in(cx, |shell, window, cx| {
            act(shell, Act::Settings, window, cx);
        });
        cx.run_until_parked();

        assert!(shell.read_with(cx, |shell, _| shell.layers.overlay
            == Overlay::Tab(Tab::Settings)));
    }
}
