//! `OB_GUI_EXIT` quits after the first presented frame. `OB_GUI_BENCH` prints the time to that frame on stderr, which is how
//! startup is measured. `OB_GUI_IDLE_SECONDS` holds the window open that long once it has settled, then prints the renders it
//! did meanwhile, the p95 of its frame build time (`frame_stats`), and the CPU and private memory (`bench`). Then
//! `OB_GUI_VISIT_ROUNDS` opens every workspace in turn that many times and prints what each round cost.

mod actions;
mod agent_attach;
mod agent_card;
mod agent_heading;
mod agent_picker;
mod agent_picker_view;
mod agent_status;
mod agent_usage_view;
mod app_log;
mod apps_menu;
mod apps_menu_view;
mod armada_screen;
mod armada_view;
mod armadas;
mod artifact_comments;
mod artifacts;
mod audit_view;
mod bench;
mod browser_panel;
mod card_menu;
mod changelog_view;
mod chart;
mod check_icon;
mod checks_view;
mod chords;
mod ci_view;
mod click_log;
mod comment_dock;
mod comment_set;
mod component_gallery;
mod composer_host;
mod context_gauge;
mod context_ring;
mod controller;
mod controls;
mod count_badge;
mod daemon;
mod diff_column;
mod diffs;
mod disconnected_banner;
mod empty_state;
mod error_log;
mod feedback_panel;
mod feedback_panel_view;
mod finished_files;
mod finished_release;
mod finished_view;
mod fleet;
mod fleet_tree;
mod fonts;
mod frame_stats;
mod full_diff;
mod gallery;
mod glyph_motion;
mod gpu_check;
mod gui_log;
mod hatch;
mod hold;
mod hold_banner;
mod icon;
mod inbox_panel;
mod inbox_panel_view;
mod indicators;
mod indicators_view;
mod key_changes;
mod key_changes_view;
mod key_groups;
mod kit;
mod launch;
mod layout;
mod layout_file;
mod lines_view;
mod local_checks;
mod local_checks_view;
mod lucide;
mod match_text;
mod matches_panel;
mod milestones;
mod milestones_view;
mod more_menu;
mod needed;
mod needed_view;
mod options;
mod orchestrator;
mod orchestrator_question;
mod orchestrator_thread;
mod overlays;
mod page_comments;
mod palette_model;
mod pane_frame;
mod panel;
mod perf_checks_view;
mod perf_dashboard_view;
mod perf_machine;
mod perf_view;
mod pr_header;
mod pr_header_view;
mod pr_log;
mod pr_merge;
mod project_menu;
mod proposals_files;
mod proposals_host;
mod providers;
mod rail;
mod recent;
mod removal;
mod removal_view;
mod repos_page;
mod repos_release;
mod repos_view;
mod requests_host;
mod requests_view;
mod resource_icon;
mod review_diff;
mod review_host;
mod running;
mod running_list;
mod running_panel_view;
mod running_view;
mod screens;
mod server_link;
mod server_log;
mod settings_agents;
mod settings_buttons;
mod settings_mods;
mod settings_states;
mod settings_view;
mod shell;
mod sidebar;
mod sides;
mod state_glyph;
mod state_plate;
mod status_bar;
mod step_list;
mod stub;
mod tab_strip;
mod table_view;
mod tabs;
mod tasks_panel;
mod tasks_panel_view;
mod terminals;
#[cfg(test)]
mod test_obd;
#[cfg(test)]
mod test_ptyd;
mod theme_file;
mod thread;
mod title_bar;
mod top_host;
mod top_keys;
mod top_state;
mod top_view;
mod turns_host;
mod versions;
mod view_mode;
mod view_read;
mod viewed_file;
mod welcome_view;
mod work_bar;
mod work_detail;
mod work_graph;
mod work_held;
mod work_kanban;
mod work_picks;
mod work_table;
mod workbench;
mod worker;
mod workspace_card;
mod workspace_list;

use std::io::Write as _;
use std::path::PathBuf;

use std::time::Instant;

use ob_gui_api::metrics;
use ob_gui_api::{Command, Target, Workspaces};

use gpui::{
    App, AppContext as _, Bounds, QuitMode, TaskExt as _, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};
use gpui_component::TitleBar;

use controller::{Controller, Leader};
use key_groups::Place;
use options::Options;
use shell::{Launch, Shell};
use worker::Settings;

const WINDOW_WIDTH: f32 = 1280.0;
const WINDOW_HEIGHT: f32 = 800.0;
const THEME_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// The server fills in the list and buttons.
fn controller(stubbed: bool) -> Controller {
    let mut commands = vec![
        Command {
            title: "Browser: show or hide beside the agent".to_owned(),
            target: Target::Button(controller::TOGGLE_BROWSER_COMMAND.to_owned()),
        },
        Command {
            title: "Gallery: theme tokens, contrast floors and frame times".to_owned(),
            target: Target::Button(gallery::TOGGLE.to_owned()),
        },
    ];
    commands.extend(gallery::theme_commands());
    if stubbed {
        commands.extend(stub::commands());
    }
    let leader =
        Leader::parse(&std::env::var("OB_GUI_LEADER").unwrap_or_else(|_| "ctrl-space".to_owned()));
    Controller::new(Workspaces::new(Vec::new()), commands).with_leader(leader)
}

fn report_palette_open(controller: &Controller) {
    let (commands, buttons) = controller.commands();
    let started = Instant::now();
    palette_model::model(&palette_model::State {
        here: Place::List,
        leader: controller.leader_name().as_deref(),
        workspaces: &[],
        armadas: &[],
        focused: false,
        cursor: palette_model::Cursor::Nowhere,
        typing: false,
        tabs: 0,
        waiting: 0,
        covered: false,
        server: status_bar::Server::Connected,
        setup: palette_model::Setup::default(),
        commands,
        buttons,
        header: &[],
        more: &[],
    });
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    writeln!(std::io::stderr(), "palette_open_ms={elapsed:.3}").unwrap_or_default();
}

/// False once the window is gone. A bad file is reported and ignored.
fn forward_theme(
    watch: &mut theme_file::Watch,
    sender: &async_channel::Sender<ob_gui_api::Theme>,
) -> bool {
    match watch.poll() {
        None => true,
        Some(Ok(theme)) => sender.send_blocking(theme).is_ok(),
        Some(Err(error)) => {
            log::warn!(
                "theme {}: {error}; keeping the current theme",
                watch.path().display()
            );
            true
        }
    }
}

/// A bad save goes to stderr and is dropped, so the theme in use stays whole.
fn watch_theme(mut watch: theme_file::Watch) -> async_channel::Receiver<ob_gui_api::Theme> {
    let (sender, receiver) = async_channel::unbounded();
    std::thread::spawn(move || {
        // Nothing is ever sent: the timeout is the wait between looks, and the loop ends with the window.
        let (_held, idle) = std::sync::mpsc::channel::<()>();
        while !sender.is_closed() {
            let _timed_out = idle.recv_timeout(THEME_POLL);
            if !forward_theme(&mut watch, &sender) {
                return;
            }
        }
    });

    receiver
}

/// `meta` is none in a stub window, which records no click.
fn start_kit(theme: &ob_gui_api::Theme, meta: Option<PathBuf>, cx: &mut App) {
    kit::init(theme, cx);
    if let Some(meta) = meta {
        click_log::install(meta, cx);
    }
}

fn main() {
    let started = Instant::now();
    let root = terminals::root_from(|name| std::env::var(name).ok());
    gui_log::init(
        std::env::var("OB_GUI_LOG").ok().as_deref(),
        &root.join(".overbridge").join("logs"),
        daemon::own_build().stamp().unwrap_or_default(),
    );
    let driver_forced = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    if let Some(reason) = gpu_check::black_window(std::path::Path::new("/"), driver_forced) {
        log::error!("{reason}");
        std::process::exit(1);
    }
    let options = Options::from_lookup(|name| std::env::var(name).ok());
    let theme_file = std::env::var_os("OB_GUI_THEME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let theme = theme_file::load(theme_file.as_deref()).unwrap_or_else(|error| {
        log::warn!(
            "theme {}: {error}; using Darcula",
            theme_file
                .as_deref()
                .map_or_else(String::new, |path| path.display().to_string())
        );
        ob_gui_api::Theme::darcula()
    });
    let theme_changes = theme_file
        .filter(|setting| options.watch_theme && theme_file::builtin(setting).is_none())
        .map(theme_file::Watch::new)
        .map(watch_theme);
    let lookup = |name: &str| std::env::var(name).ok();
    let scenario = stub::requested(lookup, std::env::args().skip(1)).unwrap_or_else(|message| {
        writeln!(std::io::stderr(), "ob-gui: {message}").unwrap_or_default();
        std::process::exit(2);
    });
    let stub = scenario.and_then(|scenario| {
        let sock = stub::socket_path(lookup, std::process::id());
        ob_gui_fixture::Server::start(&sock, scenario)
            .map_err(|error| {
                log::warn!("stub {}: {error}", sock.display());
            })
            .ok()
    });
    let controller = controller(stub.is_some());
    let mut settings = Settings::from_lookup(lookup);
    if let Some(server) = stub.as_ref() {
        settings.sock = Some(server.sock().to_path_buf());
    }
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "theme_load_ms={:.2}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    if options.report_first_frame {
        report_palette_open(&controller);
    }
    gpui_platform::application()
        .with_assets(icon::Assets)
        // macOS would otherwise keep the app running with no window to show.
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            if let Err(error) = fonts::install(cx.text_system()) {
                log::error!("{error}");
                std::process::exit(1);
            }
            start_kit(&theme, stub.is_none().then(|| root.join(".overbridge")), cx);
            let bounds = Bounds::centered(None, size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(
                        px(f32::from(metrics::size::WINDOW_MIN_WIDTH)),
                        px(f32::from(metrics::size::WINDOW_MIN_HEIGHT)),
                    )),
                    app_id: Some(icon::APP_ID.to_owned()),
                    window_decorations: Some(WindowDecorations::Client),
                    ..TitleBar::window_options()
                },
                move |window, cx| {
                    let reborrowed = &mut *window;
                    let shell = cx.new(move |cx| {
                        let launch = Launch {
                            started,
                            options,
                            theme,
                            settings,
                            stub,
                            theme_changes,
                        };
                        Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx)
                    });
                    cx.new(|cx| gpui_component::Root::new(shell, window, cx))
                },
            );
            opened.detach_and_log_err(cx);
            cx.activate(true);
        });
}
