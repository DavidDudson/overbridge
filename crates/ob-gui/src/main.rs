//! Entry point of the GUI shell. A window with the shell's title and nothing else yet; the panes mount on the
//! `ob-gui-api` layout in later changes.
//!
//! Environment: `OB_GUI_EXIT` quits after the first presented frame and `OB_GUI_BENCH` prints the time to that
//! frame on stderr, which is how CI and `just gui-bench` measure startup.

mod options;
mod shell;
mod theme_file;

use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};

use options::Options;
use shell::Shell;

const WINDOW_WIDTH: f32 = 1100.0;
const WINDOW_HEIGHT: f32 = 700.0;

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
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "theme_load_ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            move |_, cx| cx.new(|_| Shell::new(started, options, theme.clone())),
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
