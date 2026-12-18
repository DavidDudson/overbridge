//! Zed-style split diff: gutter numbers, per-hunk colouring, word-level emphasis, virtualized rows.
use std::time::Instant;

use gpui::{
    Context, Hsla, IntoElement, ParentElement, Render, Rgba, ScrollStrategy, Styled, UniformListScrollHandle, Window,
    div, font, prelude::*, px, rgb, uniform_list,
};
use similar::{ChangeTag, TextDiff};

type Segs = Vec<(String, bool)>;

enum Row {
    File(String),
    Hunk(String),
    Pair { left: Option<(u32, Segs)>, right: Option<(u32, Segs)> },
    Ctx(u32, u32, String),
}

pub struct DiffPane {
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    autoscroll: bool,
    cursor: usize,
    last_frame: Option<Instant>,
    frames: Vec<u128>,
    started: Instant,
    pub parse_ms: f64,
}

fn plain(text: &str) -> Segs {
    vec![(text.to_owned(), false)]
}

fn words(old: &str, new: &str) -> (Segs, Segs) {
    let diff = TextDiff::from_words(old, new);
    let (mut left, mut right): (Segs, Segs) = (Vec::new(), Vec::new());
    for change in diff.iter_all_changes() {
        let text = change.value().to_owned();
        match change.tag() {
            ChangeTag::Equal => {
                left.push((text.clone(), false));
                right.push((text, false));
            }
            ChangeTag::Delete => left.push((text, true)),
            ChangeTag::Insert => right.push((text, true)),
        }
    }
    (left, right)
}

fn flush(dels: &mut Vec<(u32, String)>, adds: &mut Vec<(u32, String)>, rows: &mut Vec<Row>) {
    let count = dels.len().max(adds.len());
    for ix in 0..count {
        let (del, add) = (dels.get(ix), adds.get(ix));
        rows.push(match (del, add) {
            (Some((ln, old)), Some((rn, new))) => {
                let (l, r) = words(old, new);
                Row::Pair { left: Some((*ln, l)), right: Some((*rn, r)) }
            }
            (Some((ln, old)), None) => Row::Pair { left: Some((*ln, vec![(old.clone(), true)])), right: None },
            (None, Some((rn, new))) => Row::Pair { left: None, right: Some((*rn, vec![(new.clone(), true)])) },
            (None, None) => continue,
        });
    }
    dels.clear();
    adds.clear();
}

fn parse(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let (mut dels, mut adds): (Vec<(u32, String)>, Vec<(u32, String)>) = (Vec::new(), Vec::new());
    let (mut old_ln, mut new_ln) = (0_u32, 0_u32);
    let mut in_hunk = false;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(&mut dels, &mut adds, &mut rows);
            in_hunk = false;
            rows.push(Row::File(rest.split(" b/").last().unwrap_or(rest).to_owned()));
        } else if line.starts_with("@@") {
            flush(&mut dels, &mut adds, &mut rows);
            in_hunk = true;
            let nums: Vec<&str> = line.split_whitespace().collect();
            let parse_start = |s: &str| s.trim_start_matches(['-', '+']).split(',').next().and_then(|n| n.parse().ok()).unwrap_or(1);
            old_ln = nums.get(1).map_or(1, |s| parse_start(s));
            new_ln = nums.get(2).map_or(1, |s| parse_start(s));
            rows.push(Row::Hunk(line.to_owned()));
        } else if in_hunk {
            if let Some(rest) = line.strip_prefix('-') {
                dels.push((old_ln, rest.to_owned()));
                old_ln += 1;
            } else if let Some(rest) = line.strip_prefix('+') {
                adds.push((new_ln, rest.to_owned()));
                new_ln += 1;
            } else if let Some(rest) = line.strip_prefix(' ') {
                flush(&mut dels, &mut adds, &mut rows);
                rows.push(Row::Ctx(old_ln, new_ln, rest.to_owned()));
                old_ln += 1;
                new_ln += 1;
            }
        }
    }
    flush(&mut dels, &mut adds, &mut rows);
    rows
}

fn hsla(hex: u32) -> Hsla {
    Rgba::from(rgb(hex)).into()
}

fn half(side: Option<&(u32, Segs)>, base: u32, strong: u32) -> gpui::Div {
    let cell = div().w(gpui::relative(0.5)).h(px(20.0)).flex().flex_row().overflow_hidden().whitespace_nowrap();
    match side {
        None => cell.bg(rgb(0x181825)),
        Some((ln, segs)) => cell.bg(rgb(base)).child(div().w(px(48.0)).flex_none().text_color(rgb(0x6c7086)).child(ln.to_string())).children(
            segs.iter().map(|(text, hot)| {
                let span = div().child(text.replace(' ', "\u{a0}"));
                if *hot { span.bg(rgb(strong)) } else { span }
            }),
        ),
    }
}

fn row_el(row: &Row) -> gpui::Div {
    let full = div().w_full().h(px(20.0)).flex().flex_row();
    match row {
        Row::File(name) => full.bg(rgb(0x313244)).text_color(rgb(0xf5e0dc)).child(format!(" {name}")),
        Row::Hunk(text) => full.bg(rgb(0x252a3d)).text_color(rgb(0x89b4fa)).child(text.clone()),
        Row::Ctx(old, new, text) => full
            .child(half(Some(&(*old, plain(text))), 0x1e1e2e, 0x1e1e2e))
            .child(half(Some(&(*new, plain(text))), 0x1e1e2e, 0x1e1e2e)),
        Row::Pair { left, right } => full
            .child(half(left.as_ref(), 0x3a2630, 0x7a3040))
            .child(half(right.as_ref(), 0x233a2e, 0x2f6b45)),
    }
}

impl DiffPane {
    pub fn new(range: &str) -> Self {
        let started = Instant::now();
        let output = std::process::Command::new("git")
            .args(["diff", "-U3", range, "--", "crates", "src"])
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();
        let diff_lines = output.lines().count();
        let rows = parse(&output);
        let parse_ms = started.elapsed().as_secs_f64() * 1000.0;
        eprintln!("diff_input_lines={diff_lines} rows={} parse_and_word_diff_ms={parse_ms:.1}", rows.len());
        Self {
            rows,
            scroll: UniformListScrollHandle::new(),
            autoscroll: std::env::var_os("OB_GUI_AUTOSCROLL").is_some(),
            cursor: 0,
            last_frame: None,
            frames: Vec::new(),
            started: Instant::now(),
            parse_ms,
        }
    }
}

impl Render for DiffPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.autoscroll {
            let now = Instant::now();
            if let Some(last) = self.last_frame.replace(now) {
                self.frames.push(now.duration_since(last).as_micros());
            }
            self.cursor += 6;
            if self.cursor >= self.rows.len() || self.started.elapsed().as_secs() >= 4 {
                self.autoscroll = false;
                let mut sorted = self.frames.clone();
                sorted.sort_unstable();
                let pick = |p: f64| sorted.get(((sorted.len() as f64 * p) as usize).min(sorted.len().saturating_sub(1))).copied().unwrap_or(0);
                eprintln!(
                    "scroll_frames={} p50_us={} p99_us={} max_us={} over16ms={}",
                    sorted.len(), pick(0.5), pick(0.99), sorted.last().copied().unwrap_or(0),
                    sorted.iter().filter(|us| **us > 16_700).count()
                );
            } else {
                self.scroll.scroll_to_item(self.cursor, ScrollStrategy::Top);
                window.request_animation_frame();
            }
        }
        let count = self.rows.len();
        div().size_full().bg(rgb(0x1e1e2e)).text_color(rgb(0xcdd6f4)).font(font("DejaVu Sans Mono")).text_size(px(13.0)).child(
            uniform_list("diff", count, cx.processor(|this, range: std::ops::Range<usize>, _w, _c| {
                range.filter_map(|ix| this.rows.get(ix)).map(row_el).collect::<Vec<_>>()
            }))
            .track_scroll(&self.scroll)
            .size_full(),
        )
    }
}
