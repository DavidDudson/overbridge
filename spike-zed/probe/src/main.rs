//! THROWAWAY spike for #1059. Zed's Editor + BufferDiff showing a real git diff in a GPUI window.
use std::sync::Arc;
use std::time::Instant;

use assets::Assets;
use buffer_diff::BufferDiff;
use editor::{Editor, EditorMode};
use gpui::{App, AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, px, size};
use language::Buffer;
use multi_buffer::MultiBuffer;

fn git_show(rev: &str, path: &str) -> String {
    let out = std::process::Command::new("git").args(["show", &format!("{rev}:{path}")]).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

fn main() {
    let started = Instant::now();
    let path = std::env::var("ZED_FILE").unwrap_or_else(|_| "Cargo.toml".to_owned());
    let rev = std::env::var("ZED_BASE_REV").unwrap_or_else(|_| "HEAD~40".to_owned());
    let old = git_show(&rev, &path);
    let new = std::fs::read_to_string(&path).unwrap_or_default();
    eprintln!("file={path} base_lines={} new_lines={}", old.lines().count(), new.lines().count());
    let exit = std::env::var_os("OB_GUI_EXIT").is_some();
    gpui_platform::application().with_assets(Assets).run(move |cx: &mut App| {
        release_channel::init(semver::Version::new(0, 0, 1), cx);
        Assets.load_fonts(cx).expect("fonts");
        settings::init(cx);
        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        editor::init(cx);
        eprintln!("bootstrap_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
        let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| {
                let buffer = cx.new(|cx| Buffer::local(new.clone(), cx));
                let snapshot = buffer.read(cx).text_snapshot();
                let diff = cx.new(|cx| BufferDiff::new(&snapshot, None, None, cx));
                let task = diff.update(cx, |diff, cx| diff.set_base_text(Some(Arc::from(old.as_str())), snapshot.clone(), cx));
                task.detach();
                let multi = cx.new(|cx| {
                    let mut multi = MultiBuffer::singleton(buffer.clone(), cx);
                    multi.add_diff(diff.clone(), cx);
                    multi.set_all_diff_hunks_expanded(cx);
                    multi
                });
                let editor = cx.new(|cx| Editor::new(EditorMode::full(), multi, None, window, cx));
                if std::env::var_os("ZED_AUTOSCROLL").is_some() {
                    let editor = editor.clone();
                    let mut frames: Vec<u128> = Vec::new();
                    let mut last = Instant::now();
                    let mut y = 0.0_f64;
                    fn tick(editor: gpui::Entity<Editor>, mut frames: Vec<u128>, mut last: Instant, mut y: f64, window: &mut gpui::Window, cx: &mut App) {
                        let now = Instant::now();
                        frames.push(now.duration_since(last).as_micros());
                        last = now;
                        y += 6.0;
                        if frames.len() > 240 {
                            frames.sort_unstable();
                            let pick = |p: f64| frames.get(((frames.len() as f64 * p) as usize).min(frames.len() - 1)).copied().unwrap_or(0);
                            eprintln!("scroll_frames={} p50_us={} p99_us={} max_us={}", frames.len(), pick(0.5), pick(0.99), frames.last().copied().unwrap_or(0));
                            cx.quit();
                            return;
                        }
                        editor.update(cx, |editor, cx| editor.set_scroll_position(gpui::point(0.0, y), window, cx));
                        window.on_next_frame(move |window, cx| tick(editor, frames, last, y, window, cx));
                    }
                    window.on_next_frame(move |window, cx| tick(editor, frames, last, y, window, cx));
                }
                if exit {
                    window.on_next_frame(move |_, cx| {
                        eprintln!("first_frame_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
                        cx.quit();
                    });
                }
                editor
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
