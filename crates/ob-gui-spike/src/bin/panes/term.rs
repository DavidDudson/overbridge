//! Terminal pane: alacritty_terminal (grid, parser, pty loop) rendered by GPUI divs.
use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    Context, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent, ParentElement, Render, Rgba, Styled, Window, div,
    font, prelude::*, px, rgb,
};

const FONT: &str = "DejaVu Sans Mono";
const SIZE: f32 = 14.0;

#[derive(Clone)]
struct Proxy(UnboundedSender<Event>);
impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let _ = self.0.unbounded_send(event);
    }
}

struct Dim(usize, usize);
impl Dimensions for Dim {
    fn total_lines(&self) -> usize {
        self.1
    }
    fn screen_lines(&self) -> usize {
        self.1
    }
    fn columns(&self) -> usize {
        self.0
    }
}

pub struct TermPane {
    term: Arc<FairMutex<Term<Proxy>>>,
    tx: EventLoopSender,
    focus: FocusHandle,
    cell: (f32, f32),
    size: (u16, u16),
    pub stats: Stats,
    pending_key: Option<Instant>,
}

#[derive(Default)]
pub struct Stats {
    pub key_to_paint_us: Vec<u128>,
}

fn named(color: NamedColor) -> u32 {
    match color {
        NamedColor::Black => 0x1e1e2e,
        NamedColor::Red => 0xf38ba8,
        NamedColor::Green => 0xa6e3a1,
        NamedColor::Yellow => 0xf9e2af,
        NamedColor::Blue => 0x89b4fa,
        NamedColor::Magenta => 0xf5c2e7,
        NamedColor::Cyan => 0x94e2d5,
        NamedColor::White => 0xbac2de,
        NamedColor::BrightBlack => 0x585b70,
        NamedColor::BrightRed => 0xf38ba8,
        NamedColor::BrightGreen => 0xa6e3a1,
        NamedColor::BrightYellow => 0xf9e2af,
        NamedColor::BrightBlue => 0x89b4fa,
        NamedColor::BrightMagenta => 0xf5c2e7,
        NamedColor::BrightCyan => 0x94e2d5,
        NamedColor::BrightWhite | NamedColor::Foreground | NamedColor::BrightForeground => 0xcdd6f4,
        NamedColor::Background => 0x1e1e2e,
        _ => 0xcdd6f4,
    }
}

fn indexed(ix: u8) -> u32 {
    match ix {
        0..=15 => {
            let all = [
                NamedColor::Black, NamedColor::Red, NamedColor::Green, NamedColor::Yellow, NamedColor::Blue,
                NamedColor::Magenta, NamedColor::Cyan, NamedColor::White, NamedColor::BrightBlack,
                NamedColor::BrightRed, NamedColor::BrightGreen, NamedColor::BrightYellow, NamedColor::BrightBlue,
                NamedColor::BrightMagenta, NamedColor::BrightCyan, NamedColor::BrightWhite,
            ];
            named(all[usize::from(ix)])
        }
        16..=231 => {
            let n = u32::from(ix - 16);
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            (level(n / 36) << 16) | (level((n / 6) % 6) << 8) | level(n % 6)
        }
        _ => {
            let v = 8 + u32::from(ix - 232) * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

fn resolve(color: Color) -> u32 {
    match color {
        Color::Named(n) => named(n),
        Color::Indexed(ix) => indexed(ix),
        Color::Spec(rgb) => (u32::from(rgb.r) << 16) | (u32::from(rgb.g) << 8) | u32::from(rgb.b),
    }
}

fn hsla(hex: u32) -> Hsla {
    Rgba::from(rgb(hex)).into()
}

impl TermPane {
    pub fn new(cx: &mut Context<Self>, command: Option<Vec<String>>) -> Self {
        let (tx, mut rx) = unbounded();
        let proxy = Proxy(tx);
        let cell = (8.43_f32, 17.0_f32);
        let size = (100_u16, 30_u16);
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &Dim(100, 30), proxy.clone())));
        let shell = command.and_then(|mut parts| {
            if parts.is_empty() {
                return None;
            }
            let program = parts.remove(0);
            Some(tty::Shell::new(program, parts))
        });
        let mut env = std::collections::HashMap::new();
        env.insert("TERM".to_owned(), "xterm-256color".to_owned());
        env.insert("COLORTERM".to_owned(), "truecolor".to_owned());
        let options = tty::Options { shell, env, ..tty::Options::default() };
        let window = WindowSize { num_lines: size.1, num_cols: size.0, cell_width: 8, cell_height: 17 };
        let pty = tty::new(&options, window, 1).expect("pty");
        let event_loop = EventLoop::new(term.clone(), proxy, pty, false, false).expect("loop");
        let sender = event_loop.channel();
        let _ = event_loop.spawn();
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                if matches!(event, Event::Wakeup | Event::Title(_) | Event::Bell | Event::Exit | Event::ChildExit(_)) {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
        if let Ok(text) = std::env::var("OB_AUTOTYPE") {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                for ch in text.chars().chain(std::iter::once('\r')) {
                    let _ = this.update(cx, |pane, _| pane.type_text(&ch.to_string()));
                    cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                }
            })
            .detach();
        }
        Self { term, tx: sender, focus: cx.focus_handle(), cell, size, stats: Stats::default(), pending_key: None }
    }

    pub fn send(&self, bytes: &'static [u8]) {
        let _ = self.tx.send(Msg::Input(Cow::Borrowed(bytes)));
    }

    pub fn type_text(&mut self, text: &str) {
        self.pending_key = Some(Instant::now());
        let _ = self.tx.send(Msg::Input(Cow::Owned(text.as_bytes().to_vec())));
    }

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let ctrl = key.modifiers.control;
        let bytes: Vec<u8> = match key.key.as_str() {
            "enter" => b"\r".to_vec(),
            "backspace" => vec![0x7f],
            "tab" => b"\t".to_vec(),
            "escape" => vec![0x1b],
            "up" => b"\x1b[A".to_vec(),
            "down" => b"\x1b[B".to_vec(),
            "right" => b"\x1b[C".to_vec(),
            "left" => b"\x1b[D".to_vec(),
            "home" => b"\x1b[H".to_vec(),
            "end" => b"\x1b[F".to_vec(),
            "delete" => b"\x1b[3~".to_vec(),
            "pageup" => b"\x1b[5~".to_vec(),
            "pagedown" => b"\x1b[6~".to_vec(),
            other if ctrl && other.len() == 1 => {
                vec![other.as_bytes()[0].to_ascii_lowercase() & 0x1f]
            }
            _ => match &key.key_char {
                Some(text) => text.as_bytes().to_vec(),
                None => return,
            },
        };
        self.pending_key = Some(Instant::now());
        let _ = self.tx.send(Msg::Input(Cow::Owned(bytes)));
    }
}

impl Focusable for TermPane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TermPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(started) = self.pending_key.take() {
            window.on_next_frame(move |_, _| {
                eprintln!("key_to_next_frame_us={}", started.elapsed().as_micros());
            });
        }
        let view = window.viewport_size();
        let cols = ((f32::from(view.width) / self.cell.0) as u16).max(10);
        let rows = (((f32::from(view.height) - 32.0) / self.cell.1) as u16).max(3);
        if (cols, rows) != self.size {
            self.size = (cols, rows);
            self.term.lock().resize(Dim(usize::from(cols), usize::from(rows)));
            let _ = self.tx.send(Msg::Resize(WindowSize { num_lines: rows, num_cols: cols, cell_width: 8, cell_height: 17 }));
        }
        let mut lines: Vec<Vec<(String, u32, u32)>> = vec![Vec::new(); usize::from(rows)];
        {
            let term = self.term.lock();
            let content = term.renderable_content();
            let cursor = content.cursor.point;
            for cell in content.display_iter {
                let row = usize::try_from(cell.point.line.0).unwrap_or(0);
                let Some(line) = lines.get_mut(row) else { continue };
                let (mut fg, mut bg) = (resolve(cell.fg), resolve(cell.bg));
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.point == cursor {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                match line.last_mut() {
                    Some((text, f, b)) if *f == fg && *b == bg => text.push(cell.c),
                    _ => line.push((cell.c.to_string(), fg, bg)),
                }
            }
        }
        div()
            .id("term")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .bg(rgb(0x1e1e2e))
            .font(font(FONT))
            .text_size(px(SIZE))
            .children(lines.into_iter().map(|runs| {
                div().h(px(self.cell.1)).flex().flex_row().whitespace_nowrap().children(runs.into_iter().map(
                    |(text, fg, bg)| div().bg(hsla(bg)).text_color(hsla(fg)).child(text.replace(' ', "\u{a0}")),
                ))
            }))
    }
}
