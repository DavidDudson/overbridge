//! Evaluation harness: gpui-component's Diff over a real patch (issue 1082).
//!
//! Env: OB_PATCH=<patch file>, OB_MODE=split|unified, OB_SCROLL_SECS=<n> (default 6), OB_STEP=<lines per frame>.
//! Prints one `key=value` line per measurement on stderr and quits.
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
use gpui_component::diff::{Diff, DiffFile, DiffLinePosition, DiffMode, DiffSide, DiffState};
use gpui_component::{ActiveTheme as _, Root, v_flex};

fn env_or<T: std::str::FromStr>(name: &str, fallback: T) -> T {
    std::env::var(name).ok().and_then(|raw| raw.parse().ok()).unwrap_or(fallback)
}

/// User plus system CPU time of this process, in milliseconds.
fn cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let tail = stat.rsplit(')').next().unwrap_or("");
    let fields: Vec<&str> = tail.split_whitespace().collect();
    let ticks = |ix: usize| fields.get(ix).and_then(|raw| raw.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks(11) + ticks(12)) * 10.0
}

fn pss_mb() -> f64 {
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let kb = rollup
        .lines()
        .find_map(|line| line.strip_prefix("Pss:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|raw| raw.parse::<f64>().ok())
        .unwrap_or(0.0);
    kb / 1024.0
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    sorted.get(((sorted.len() as f64 * share) as usize).min(last)).copied().unwrap_or(0.0)
}

struct Kit {
    diff: Entity<DiffState>,
    started: Instant,
    positions: Vec<DiffLinePosition>,
    cursor: usize,
    step: usize,
    budget: Duration,
    frames: Vec<f64>,
    last: Option<Instant>,
    cpu_start: f64,
    scroll_start: Option<Instant>,
    done: bool,
}

impl Render for Kit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if self.scroll_start.is_none() {
            eprintln!("first_frame_ms={:.1}", self.started.elapsed().as_secs_f64() * 1000.0);
            self.scroll_start = Some(now);
            self.cpu_start = cpu_ms();
        } else if let Some(last) = self.last {
            self.frames.push(now.duration_since(last).as_secs_f64() * 1000.0);
        }
        self.last = Some(now);
        let elapsed = self.scroll_start.map_or(Duration::ZERO, |start| now.duration_since(start));
        if elapsed >= self.budget || self.cursor >= self.positions.len() {
            if !self.done {
                self.done = true;
                let cpu = cpu_ms() - self.cpu_start;
                let mut sorted = self.frames.clone();
                sorted.sort_by(f64::total_cmp);
                eprintln!(
                    "scroll_frames={} frame_p50_ms={:.2} frame_p99_ms={:.2} frame_max_ms={:.2} over_16_7ms={} cpu_ms_per_frame={:.2} lines_scrolled={}",
                    sorted.len(),
                    percentile(&sorted, 0.5),
                    percentile(&sorted, 0.99),
                    sorted.last().copied().unwrap_or(0.0),
                    sorted.iter().filter(|ms| **ms > 16.8).count(),
                    cpu / sorted.len().max(1) as f64,
                    self.cursor,
                );
                eprintln!("pss_mb={:.1}", pss_mb());
                cx.quit();
            }
        } else {
            let position = self.positions[self.cursor].clone();
            self.cursor += self.step;
            let diff = self.diff.clone();
            window.on_next_frame(move |window, cx| {
                diff.update(cx, |state, cx| state.scroll_to_line(position, cx));
                window.refresh();
            });
        }
        v_flex().size_full().bg(cx.theme().background).text_color(cx.theme().foreground).child(Diff::new(&self.diff))
    }
}

fn main() {
    let started = Instant::now();
    let patch = std::fs::read_to_string(std::env::var("OB_PATCH").unwrap_or_default()).unwrap_or_default();
    let mode = if std::env::var("OB_MODE").is_ok_and(|mode| mode == "split") { DiffMode::Split } else { DiffMode::Unified };
    let parse = Instant::now();
    let files = DiffFile::parse(&patch).unwrap_or_default();
    eprintln!("patch_lines={} files={} parse_ms={:.1}", patch.lines().count(), files.len(), parse.elapsed().as_secs_f64() * 1000.0);
    let positions: Vec<DiffLinePosition> = files
        .iter()
        .flat_map(|file| {
            file.source_lines()
                .filter(|(position, _)| position.side() == DiffSide::Modified)
                .map(|(position, _)| position)
                .collect::<Vec<_>>()
        })
        .collect();
    eprintln!("modified_source_lines={}", positions.len());
    let budget = Duration::from_secs(env_or("OB_SCROLL_SECS", 6));
    let step: usize = env_or("OB_STEP", 6);
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1280.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| {
                let build = Instant::now();
                let diff = cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
                eprintln!("state_new_ms={:.1}", build.elapsed().as_secs_f64() * 1000.0);
                let view = cx.new(|_| Kit {
                    diff,
                    started,
                    positions,
                    cursor: 0,
                    step,
                    budget,
                    frames: Vec::new(),
                    last: None,
                    cpu_start: 0.0,
                    scroll_start: None,
                    done: false,
                });
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
