//! Split diff in iced: same parser and word emphasis as the GPUI spike. iced has no virtual list, so the visible
//! window of rows is built by hand from a cursor (rows are fixed 20 px) and wheel events move the cursor.
use std::time::Instant;

use iced::widget::{column, container, mouse_area, responsive, row, rich_text, span, text};
use iced::{Background, Color, Element, Font, Length, Subscription, mouse, window};
use similar::{ChangeTag, TextDiff};

const MONO: Font = Font::with_name("DejaVu Sans Mono");
const ROW_H: f32 = 20.0;

type Segs = Vec<(String, bool)>;

enum Row {
    File(String),
    Hunk(String),
    Pair { left: Option<(u32, Segs)>, right: Option<(u32, Segs)> },
    Ctx(u32, u32, String),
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


pub struct DiffPane {
    rows: Vec<Row>,
    cursor: usize,
    autoscroll: bool,
    last_frame: Option<Instant>,
    frames: Vec<u128>,
    started: Option<Instant>,
    limit_secs: u64,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Wheel(mouse::ScrollDelta),
    Frame(Instant),
}

fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn half<'a>(side: Option<&'a (u32, Segs)>, base: u32, strong: u32) -> Element<'a, Msg> {
    let cell = |inner: Element<'a, Msg>, bg: u32| {
        container(inner).width(Length::FillPortion(1)).height(ROW_H).clip(true).style(move |_| container::Style {
            background: Some(Background::Color(rgb(bg))),
            ..container::Style::default()
        })
    };
    match side {
        None => cell(text("").into(), 0x181825).into(),
        Some((ln, segs)) => {
            let spans: Vec<_> = segs
                .iter()
                .map(|(t, hot)| {
                    let s = span(t.clone()).font(MONO);
                    if *hot { s.background(rgb(strong)) } else { s }
                })
                .collect();
            let gutter = container(text(ln.to_string()).font(MONO).size(13).color(rgb(0x6c7086))).width(48);
            cell(row![gutter, rich_text::<(), _, _, _>(spans).size(13).wrapping(text::Wrapping::None)].into(), base).into()
        }
    }
}

fn full<'a>(inner: Element<'a, Msg>, bg: u32) -> Element<'a, Msg> {
    container(inner).width(Length::Fill).height(ROW_H).clip(true).style(move |_| container::Style {
        background: Some(Background::Color(rgb(bg))),
        ..container::Style::default()
    }).into()
}

fn row_el(r: &Row) -> Element<'_, Msg> {
    match r {
        Row::File(name) => full(text(format!(" {name}")).font(MONO).size(13).color(rgb(0xf5e0dc)).into(), 0x313244),
        Row::Hunk(t) => full(text(t.clone()).font(MONO).size(13).color(rgb(0x89b4fa)).into(), 0x252a3d),
        Row::Ctx(..) => ctx_el(r),
        Row::Pair { left, right } => row![half(left.as_ref(), 0x3a2630, 0x7a3040), half(right.as_ref(), 0x233a2e, 0x2f6b45)]
            .width(Length::Fill)
            .into(),
    }
}

fn ctx_el(r: &Row) -> Element<'_, Msg> {
    let Row::Ctx(old, new, t) = r else { return text("").into() };
    let side = |n: u32| {
        container(row![
            container(text(n.to_string()).font(MONO).size(13).color(rgb(0x6c7086))).width(48),
            text(t.clone()).font(MONO).size(13).wrapping(text::Wrapping::None)
        ])
        .width(Length::FillPortion(1))
        .clip(true)
    };
    container(row![side(*old), side(*new)]).width(Length::Fill).height(ROW_H).into()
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
        let start = std::env::var("OB_GUI_SCROLL_START").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        Self {
            rows,
            cursor: start,
            autoscroll: std::env::var_os("OB_GUI_AUTOSCROLL").is_some(),
            last_frame: None,
            frames: Vec::new(),
            started: None,
            limit_secs: std::env::var("OB_GUI_SCROLL_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(4),
        }
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        if self.autoscroll { window::frames().map(Msg::Frame) } else { Subscription::none() }
    }

    pub fn update(&mut self, msg: Msg) {
        let last = self.rows.len().saturating_sub(1);
        match msg {
            Msg::Wheel(delta) => {
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * 3.0,
                    mouse::ScrollDelta::Pixels { y, .. } => y / ROW_H,
                };
                self.cursor = (self.cursor as f32 - lines).clamp(0.0, last as f32) as usize;
            }
            Msg::Frame(now) => {
                if !self.autoscroll {
                    return;
                }
                let started = *self.started.get_or_insert(now);
                if let Some(prev) = self.last_frame.replace(now) {
                    self.frames.push(now.duration_since(prev).as_micros());
                }
                self.cursor += 6;
                if self.cursor >= last || now.duration_since(started).as_secs() >= self.limit_secs {
                    self.autoscroll = false;
                    let mut sorted = self.frames.clone();
                    sorted.sort_unstable();
                    let pick = |p: f64| {
                        sorted.get(((sorted.len() as f64 * p) as usize).min(sorted.len().saturating_sub(1))).copied().unwrap_or(0)
                    };
                    eprintln!(
                        "scroll_frames={} p50_us={} p99_us={} max_us={} over16ms={}",
                        sorted.len(),
                        pick(0.5),
                        pick(0.99),
                        sorted.last().copied().unwrap_or(0),
                        sorted.iter().filter(|us| **us > 16_700).count()
                    );
                }
            }
        }
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let body = responsive(move |size| {
            let count = (size.height / ROW_H) as usize + 2;
            let end = (self.cursor + count).min(self.rows.len());
            column(self.rows[self.cursor.min(end)..end].iter().map(row_el)).into()
        });
        mouse_area(container(body).width(Length::Fill).height(Length::Fill).style(|_| container::Style {
            background: Some(Background::Color(rgb(0x1e1e2e))),
            text_color: Some(rgb(0xcdd6f4)),
            ..container::Style::default()
        }))
        .on_scroll(Msg::Wheel)
        .into()
    }
}
