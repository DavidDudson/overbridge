//! Entry point of the GUI shell. A window with the shell's title and nothing else yet; the panes mount on the
//! `ob-gui-api` layout in later changes.
//!
//! Environment: `OB_GUI_EXIT` quits after the first presented frame and `OB_GUI_BENCH` prints the time to that
//! frame on stderr, which is how CI and `just gui-bench` measure startup. `OB_GUI_IDLE_SECONDS` holds the window open that
//! long once it has settled and then prints how many renders it did meanwhile and the p95 of its frame build time (`frame_stats`).

mod controller;
mod daemon;
mod diffs;
mod frame_stats;
mod options;
mod shell;
mod sidebar;
mod terminals;
mod theme_file;
mod top_host;
mod top_view;
mod worker;
mod workspace_list;

use std::io::Write as _;
use std::path::{Path, PathBuf};

use std::time::Instant;

use ob_browser::{Session, TOGGLE_COMMAND, detect};
use ob_gui_api::{Command, Key, Modifiers, Target, WORKSPACE_LIST, Workspaces, action_commands};
use ob_proto::gui::{Sidebar, Top};
use serde::de::DeserializeOwned;

use gpui::{App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use controller::Controller;
use options::Options;
use shell::{Launch, Shell};
use worker::Settings;

const WINDOW_WIDTH: f32 = 1100.0;
const WINDOW_HEIGHT: f32 = 700.0;

/// A saved model file named by the environment variable `name`; none when it is unset, or unreadable (said on stderr).
fn load_model<T: DeserializeOwned>(name: &str) -> Option<T> {
    let path = std::env::var_os(name).filter(|path| !path.is_empty())?;
    sidebar::load(Path::new(&path))
        .map_err(|error| {
            writeln!(
                std::io::stderr(),
                "ob-gui: {name} {}: {error}",
                Path::new(&path).display()
            )
            .unwrap_or_default();
        })
        .ok()
}

/// The window's key state: the cards of `OB_GUI_SIDEBAR` and the palette commands for the list keys plus the
/// buttons of `OB_GUI_TOP`.
fn controller() -> Controller {
    let cards = load_model::<Sidebar>("OB_GUI_SIDEBAR")
        .map_or_else(Vec::new, |model| sidebar::cards(&model, None));
    let mut commands = action_commands(&WORKSPACE_LIST);
    if let Some(top) = load_model::<Top>("OB_GUI_TOP") {
        commands.extend(sidebar::buttons(&top));
    }
    commands.push(Command {
        title: "Browser: show or hide in the diff pane".to_owned(),
        target: Target::Button(TOGGLE_COMMAND.to_owned()),
    });
    let window_available = !matches!(
        detect(&|name| std::env::var(name).ok(), cfg!(target_os = "macos")),
        Session::Unsupported(_)
    );
    Controller::new(Workspaces::new(cards), commands, window_available)
}

/// Print how long opening the palette and typing a two-letter query takes, then close it again.
fn report_palette_open(controller: &mut Controller) {
    let keys = [
        ("k", Modifiers::CTRL, None),
        ("r", Modifiers::NONE, Some("r")),
        ("e", Modifiers::NONE, Some("e")),
    ];
    let started = Instant::now();
    for (name, modifiers, text) in keys {
        let key = Key {
            name: name.to_owned(),
            modifiers,
        };
        controller.press(&key, text);
    }
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    let escape = Key {
        name: "escape".to_owned(),
        modifiers: Modifiers::NONE,
    };
    controller.press(&escape, None);
    writeln!(std::io::stderr(), "palette_open_ms={elapsed:.3}").unwrap_or_default();
}

fn main() {
    let started = Instant::now();
    let options = Options::from_lookup(|name| std::env::var(name).ok());
    let theme_file = std::env::var_os("OB_GUI_THEME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let theme = theme_file::load(theme_file.as_deref()).unwrap_or_else(|error| {
        writeln!(
            std::io::stderr(),
            "ob-gui: theme {}: {error}; using Darcula",
            theme_file
                .as_deref()
                .map_or_else(String::new, |path| path.display().to_string())
        )
        .unwrap_or_default();
        ob_gui_api::Theme::darcula()
    });
    let mut controller = controller();
    let settings = Settings::from_lookup(|name| std::env::var(name).ok());
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "theme_load_ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    if options.report_first_frame {
        report_palette_open(&mut controller);
    }
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            move |_, cx| {
                cx.new(|cx| {
                    let launch = Launch {
                        started,
                        options,
                        theme,
                        settings,
                    };
                    Shell::new(launch, controller, cx.focus_handle())
                })
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
