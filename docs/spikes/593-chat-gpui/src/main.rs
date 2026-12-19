//! Chat transcript and composer on GPUI (issue 593): a 10,000-entry virtualised transcript, streaming markdown,
//! code blocks, tool cards and a multi-line composer, driven through scripted phases while frame intervals, CPU and
//! memory are read. Prints one line per phase on stderr and quits.
//!
//! Env: OB_ENTRIES (default 10000), OB_IDLE_SECS (default 10).

mod composer;
mod stats;
mod transcript;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use composer::Composer;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, EntityInputHandler, FontWeight, HighlightStyle, Hsla, IntoElement, ListAlignment, ListOffset,
    ListState, ParentElement, Render, Styled, StyledText, Window, WindowBounds, WindowOptions, div, list, prelude::*, px,
    rgb, size,
};
use transcript::{Block, Entry, Inline, Token};

const MONO: &str = "DejaVu Sans Mono";
const SCROLL_FRAMES: usize = 240;
const JUMP_FRAMES: usize = 60;
const RESIZE_FRAMES: usize = 60;
const STREAM_FRAMES: usize = 240;
const TYPE_FRAMES: usize = 300;
const PASTE_FRAMES: usize = 20;
const STREAM_WORDS_PER_FRAME: usize = 3;

fn env_or<T: std::str::FromStr>(name: &str, fallback: T) -> T {
    std::env::var(name).ok().and_then(|raw| raw.parse().ok()).unwrap_or(fallback)
}

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn inline_style(kind: Inline) -> HighlightStyle {
    match kind {
        Inline::Code => HighlightStyle { color: Some(color(0xe6b673)), background_color: Some(color(0x35373b)), ..Default::default() },
        Inline::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
    }
}

fn token_style(kind: Token) -> HighlightStyle {
    let hex = match kind {
        Token::Keyword => 0xcc7832,
        Token::Number => 0x6897bb,
        Token::Comment => 0x808080,
        Token::Text => 0xa9b7c6,
    };
    HighlightStyle { color: Some(color(hex)), ..Default::default() }
}

fn render_block(block: &Block) -> AnyElement {
    match block {
        Block::Heading(text) => div().font_weight(FontWeight::BOLD).text_size(px(16.)).child(text.clone()).into_any_element(),
        Block::Paragraph(text, spans) => div()
            .child(StyledText::new(text.clone()).with_highlights(spans.iter().map(|(range, kind)| (range.clone(), inline_style(*kind)))))
            .into_any_element(),
        Block::Bullet(text, spans) => div()
            .flex()
            .gap(px(6.))
            .child("•")
            .child(StyledText::new(text.clone()).with_highlights(spans.iter().map(|(range, kind)| (range.clone(), inline_style(*kind)))))
            .into_any_element(),
        Block::Code(lines) => div()
            .flex()
            .flex_col()
            .bg(color(0x1e1f22))
            .rounded(px(4.))
            .p(px(8.))
            .font_family(MONO)
            .text_size(px(12.))
            .children(lines.iter().map(|(text, found)| {
                StyledText::new(if text.is_empty() { " ".to_owned() } else { text.clone() })
                    .with_highlights(found.iter().map(|(range, kind)| (range.clone(), token_style(*kind))))
            }))
            .into_any_element(),
    }
}

fn render_entry(entry: &Entry) -> AnyElement {
    let frame = div().w_full().px(px(16.)).py(px(8.)).text_color(color(0xdfe1e5)).text_size(px(14.));
    match entry {
        Entry::User(text) => frame
            .child(div().bg(color(0x2f3a4a)).rounded(px(6.)).p(px(8.)).child(text.clone()))
            .into_any_element(),
        Entry::Assistant { blocks, .. } => frame
            .child(div().flex().flex_col().gap(px(6.)).children(blocks.iter().map(render_block)))
            .into_any_element(),
        Entry::Tool { name, input, output } => frame
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(color(0x4e5157))
                    .rounded(px(6.))
                    .child(div().bg(color(0x2b2d30)).px(px(8.)).py(px(4.)).font_family(MONO).text_size(px(12.)).child(format!("{name}  {input}")))
                    .child(
                        div()
                            .p(px(8.))
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(color(0x9aa0a6))
                            .children(output.iter().take(6).cloned())
                            .when(output.len() > 6, |card| card.child(format!("… {} more lines", output.len() - 6))),
                    ),
            )
            .into_any_element(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Scroll,
    Jump,
    Resize,
    Stream,
    Type,
    Paste,
    Idle,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Scroll => "scroll",
            Self::Jump => "jump",
            Self::Resize => "resize",
            Self::Stream => "stream",
            Self::Type => "type",
            Self::Paste => "paste",
            Self::Idle => "idle",
        }
    }

    fn frames(self) -> usize {
        match self {
            Self::Scroll => SCROLL_FRAMES,
            Self::Jump => JUMP_FRAMES,
            Self::Resize => RESIZE_FRAMES,
            Self::Stream => STREAM_FRAMES,
            Self::Type => TYPE_FRAMES,
            Self::Paste => PASTE_FRAMES,
            Self::Idle => 0,
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Scroll => Self::Jump,
            Self::Jump => Self::Resize,
            Self::Resize => Self::Stream,
            Self::Stream => Self::Type,
            Self::Type => Self::Paste,
            Self::Paste | Self::Idle => Self::Idle,
        }
    }
}

struct Chat {
    list_state: ListState,
    entries: Rc<RefCell<Vec<Entry>>>,
    composer: Entity<Composer>,
    started: Instant,
    phase: Phase,
    frame: usize,
    frames: Vec<f64>,
    last_render: Option<Instant>,
    phase_cpu_start: f64,
    renders: usize,
    first_render: bool,
    ime_ok: bool,
    streamed: String,
}

impl Chat {
    fn finish_phase(&mut self, window: &Window, cx: &mut Context<Self>) {
        let used = stats::cpu_ms() - self.phase_cpu_start;
        stats::report(self.phase.name(), &self.frames, used);
        if self.phase == Phase::Resize {
            eprintln!("resize: viewport_after={:?}", window.viewport_size());
        }
        if self.phase == Phase::Type {
            eprintln!("type: ime_composition_ok={}", self.ime_ok);
        }
        self.phase = self.phase.next();
        self.frame = 0;
        self.frames.clear();
        self.last_render = None;
        self.phase_cpu_start = stats::cpu_ms();
        if self.phase == Phase::Stream {
            let count = self.entries.borrow().len();
            self.entries.borrow_mut().push(Entry::Assistant { raw: String::new(), blocks: Vec::new() });
            self.list_state.splice(count..count, 1);
            self.list_state.set_follow_mode(gpui::FollowMode::Tail);
            self.list_state.scroll_to_end();
        }
        if self.phase == Phase::Idle {
            let renders_before = self.renders;
            let cpu_before = stats::cpu_ms();
            let seconds = env_or("OB_IDLE_SECS", 10u64);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(seconds)).await;
                this.update(cx, |this, cx| {
                    eprintln!(
                        "idle: seconds={seconds} renders={} cpu_percent={:.2}",
                        this.renders - renders_before,
                        (stats::cpu_ms() - cpu_before) / (seconds as f64 * 1000.0) * 100.0
                    );
                    eprintln!("memory: pss_mb={:.1} rss_mb={:.1}", stats::pss_mb(), stats::rss_mb());
                    cx.quit();
                })
                .ok();
            })
            .detach();
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.frame += 1;
        let frame = self.frame;
        match self.phase {
            Phase::Scroll => {
                let step = if frame < SCROLL_FRAMES / 2 { -60.0 } else { 60.0 };
                self.list_state.scroll_by(px(step));
            }
            Phase::Jump => {
                let count = self.entries.borrow().len();
                self.list_state.scroll_to(ListOffset { item_ix: frame * 3331 % count, offset_in_item: px(0.) });
            }
            Phase::Resize => {
                let width = if (frame / 2) % 2 == 0 { 1280.0 } else { 960.0 };
                window.resize(size(px(width), px(760.)));
            }
            Phase::Stream => {
                let words = ["frame", "budget", "scroll", "token", "cache", "layout", "`code`", "**bold**", "pane", "queue"];
                for offset in 0..STREAM_WORDS_PER_FRAME {
                    self.streamed.push_str(words[(frame * 7 + offset) % words.len()]);
                    self.streamed.push(' ');
                }
                if frame % 12 == 0 {
                    self.streamed.push_str("\n- item\n");
                }
                let mut entries = self.entries.borrow_mut();
                let last = entries.len() - 1;
                entries[last] = Entry::Assistant { raw: self.streamed.clone(), blocks: transcript::parse(&self.streamed) };
                drop(entries);
                self.list_state.splice(last..last + 1, 1);
            }
            Phase::Type => {
                let composer = self.composer.clone();
                let text = if frame % 40 == 0 { "\n" } else { "a" };
                composer.update(cx, |input, cx| match frame {
                    100 => input.replace_and_mark_text_in_range(None, "n", Some(1..1), window, cx),
                    101 => input.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx),
                    102 => input.replace_and_mark_text_in_range(None, "你", Some(1..1), window, cx),
                    103 => input.replace_text_in_range(None, "你", window, cx),
                    _ => input.replace_text_in_range(None, text, window, cx),
                });
                if frame == 103 {
                    self.ime_ok = self.composer.read(cx).marked_range.is_none() && self.composer.read(cx).content.ends_with('你');
                }
            }
            Phase::Paste => {
                if frame == 1 {
                    let mut text = String::new();
                    for line in 0..250 {
                        text.push_str(&format!("pasted line {line}: the quick brown fox jumps over the lazy dog, again and again\n"));
                    }
                    self.composer.update(cx, |input, cx| input.replace_text_in_range(None, &text, window, cx));
                }
            }
            Phase::Idle => {}
        }
        if self.phase != Phase::Idle && self.frame >= self.phase.frames() {
            self.finish_phase(window, cx);
        }
    }
}

impl Render for Chat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        self.renders += 1;
        if self.first_render {
            self.first_render = false;
            eprintln!("first_frame_ms={:.1}", self.started.elapsed().as_secs_f64() * 1000.0);
            self.phase_cpu_start = stats::cpu_ms();
        } else if let Some(last) = self.last_render {
            self.frames.push(now.duration_since(last).as_secs_f64() * 1000.0);
        }
        self.last_render = Some(now);
        if self.phase != Phase::Idle {
            let entity = cx.entity();
            window.on_next_frame(move |window, cx| {
                entity.update(cx, |this, cx| this.advance(window, cx));
                window.refresh();
            });
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(color(0x1e1f22))
            .child(list(self.list_state.clone(), {
                let entries = self.entries.clone();
                move |index, _window, _cx| render_entry(&entries.borrow()[index])
            }).flex_1())
            .child(self.composer.clone())
    }
}

fn main() {
    let started = Instant::now();
    let count: usize = env_or("OB_ENTRIES", 10_000);
    let built = Instant::now();
    let entries = transcript::generate(count);
    let blocks: usize = entries.iter().map(|entry| if let Entry::Assistant { blocks, .. } = entry { blocks.len() } else { 0 }).sum();
    eprintln!("entries={count} markdown_blocks={blocks} model_build_ms={:.1}", built.elapsed().as_secs_f64() * 1000.0);
    let entries = Rc::new(RefCell::new(entries));
    gpui_platform::application().run(move |cx: &mut App| {
        composer::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1280.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| {
                let composer = cx.new(Composer::new);
                window.focus(&gpui::Focusable::focus_handle(composer.read(cx), cx), cx);
                let list_state = ListState::new(count, ListAlignment::Bottom, px(600.));
                cx.new(|_| Chat {
                    list_state,
                    entries,
                    composer,
                    started,
                    phase: Phase::Scroll,
                    frame: 0,
                    frames: Vec::new(),
                    last_render: None,
                    phase_cpu_start: 0.0,
                    renders: 0,
                    first_render: true,
                    ime_ok: false,
                    streamed: String::new(),
                })
            },
        );
        opened.detach_and_log_err(cx);
        cx.activate(true);
    });
}
