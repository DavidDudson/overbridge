//! THROWAWAY spike for #1059. Zed's terminal + terminal_view in a GPUI window with no workspace or project.
use std::time::{Duration, Instant};

use assets::Assets;
use gpui::{App, AppContext as _, Bounds, TaskExt as _, WeakEntity, WindowBounds, WindowOptions, px, size};
use settings::Settings as _;
use terminal::terminal_settings::TerminalSettings;
use terminal::{TerminalBuilder, TerminalMode};
use terminal_view::TerminalView;
use util::paths::PathStyle;

fn main() {
    let started = Instant::now();
    let exit = std::env::var_os("OB_GUI_EXIT").is_some();
    gpui_platform::application().with_assets(Assets).run(move |cx: &mut App| {
        release_channel::init(semver::Version::new(0, 0, 1), cx);
        Assets.load_fonts(cx).expect("fonts");
        settings::init(cx);
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        editor::init(cx);
        terminal_view::init(cx);
        let settings = TerminalSettings::get_global(cx).clone();
        let mut env = collections::HashMap::default();
        env.insert("TERM".to_owned(), "xterm-256color".to_owned());
        let shell = match std::env::var("ZED_TERM_CMD") {
            Ok(program) => task::Shell::Program(program),
            Err(_) => settings.shell,
        };
        let build = TerminalBuilder::new(
            None,
            TerminalMode::interactive(),
            shell,
            env,
            settings.cursor_shape,
            settings.alternate_scroll,
            settings.max_scroll_history_lines,
            settings.path_hyperlink_regexes,
            Duration::from_millis(settings.path_hyperlink_timeout_ms),
            false,
            1,
            cx,
            Vec::new(),
            PathStyle::local(),
        );
        cx.spawn(async move |cx| {
            let Ok(builder) = build.await else { return };
            cx.update(|cx| {
                let terminal = cx.new(|cx| builder.subscribe(cx));
                let bounds = Bounds::centered(None, size(px(1000.0), px(700.0)), cx);
                let opened = cx.open_window(
                    WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                    move |window, cx| {
                        let view = cx.new(|cx| {
                            TerminalView::new(terminal.clone(), WeakEntity::new_invalid(), None, WeakEntity::new_invalid(), window, cx)
                        });
                        if exit {
                            window.on_next_frame(move |_, cx| {
                                eprintln!("first_frame_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
                                cx.quit();
                            });
                        }
                        view
                    },
                );
                opened.detach_and_log_err(cx);
                cx.activate(true);
            });
        })
        .detach();
    });
}
