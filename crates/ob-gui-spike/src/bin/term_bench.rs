//! Throwaway: alacritty_terminal parse throughput, memory and byte-ring replay correctness.
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;

struct Quiet;
impl EventListener for Quiet {
    fn send_event(&self, _event: Event) {}
}

struct Dim {
    cols: usize,
    lines: usize,
}
impl Dimensions for Dim {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

fn term(cols: usize, lines: usize, scrollback: usize) -> Term<Quiet> {
    let config = Config { scrolling_history: scrollback, ..Config::default() };
    Term::new(config, &Dim { cols, lines }, Quiet)
}

fn screen(term: &Term<Quiet>, cols: usize, lines: usize) -> String {
    let mut out = String::new();
    for line in 0..lines {
        for col in 0..cols {
            out.push(term.grid()[Line(i32::try_from(line).unwrap_or(0))][Column(col)].c);
        }
        out.push('\n');
    }
    out
}

fn colour_lines(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for ix in 0..count {
        out.extend_from_slice(
            format!("\x1b[38;2;{};{};{}m line {ix} the quick brown fox jumps over the lazy dog \x1b[0m\r\n", ix % 255, (ix * 7) % 255, (ix * 13) % 255)
                .as_bytes(),
        );
    }
    out
}

/// A Claude-like inline redraw: erase the previous block with relative moves, then draw it again.
fn inline_redraw(frames: usize, block: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for frame in 0..frames {
        if frame > 0 {
            for _ in 0..block {
                out.extend_from_slice(b"\x1b[2K\x1b[1A");
            }
            out.extend_from_slice(b"\x1b[2K\r");
        }
        for row in 0..block {
            out.extend_from_slice(format!("\x1b[1mframe {frame} row {row}\x1b[0m status text here\r\n").as_bytes());
        }
    }
    out
}

fn main() {
    let data = colour_lines(1_000_000);
    let mb = data.len() as f64 / 1e6;
    let base = rss_kb();
    let mut t = term(200, 50, 10_000);
    let mut parser: Processor = Processor::new();
    let start = Instant::now();
    parser.advance(&mut t, &data);
    let secs = start.elapsed().as_secs_f64();
    eprintln!("throughput_mb_s={:.0} (stream {mb:.0} MB in {secs:.2}s)", mb / secs);
    eprintln!("term_rss_delta_kb={} scrollback=10000 cols=200", rss_kb() - base);

    let redraw = inline_redraw(2000, 8);
    let mut full = term(120, 30, 1000);
    let mut parser_full: Processor = Processor::new();
    parser_full.advance(&mut full, &redraw);
    let want = screen(&full, 120, 30);
    for cap in [256 * 1024usize, 4096, 777, 100] {
        let from = redraw.len().saturating_sub(cap);
        let mut ring = term(120, 30, 1000);
        let mut parser_ring: Processor = Processor::new();
        parser_ring.advance(&mut ring, &redraw[from..]);
        let got = screen(&ring, 120, 30);
        eprintln!("ring_cap={cap} replay_matches_full_feed={}", got == want);
    }
}
