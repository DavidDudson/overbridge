//! Where the viewport shows a web link: an OSC 8 hyperlink, or a URL written out in the text.

use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions as _, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};

/// One row's stretch of a link. A link that wraps has one per row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub row: usize,
    pub start_column: usize,
    /// Exclusive.
    pub end_column: usize,
    pub url: Arc<str>,
}

struct Glyph {
    row: Option<usize>,
    column: usize,
    width: usize,
    ch: char,
}

/// The program names the target, so only the web may be opened from it.
fn web(url: &str) -> bool {
    let starts = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    };
    (starts("http://") || starts("https://")) && !url.chars().any(char::is_control)
}

fn ends_url(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(ch, '<' | '>' | '"' | '\'' | '`' | '{' | '}' | '|' | '\\' | '^')
        // box drawing frames the text around it
        || ('\u{2500}'..='\u{259f}').contains(&ch)
}

/// Without the punctuation that ends a sentence or closes a bracket around the URL.
fn trimmed(mut url: &[char]) -> &[char] {
    let count = |wanted: char| url.iter().filter(|ch| **ch == wanted).count();
    // counted once: a long run of brackets must not rescan the URL per character
    let mut round = count(')').saturating_sub(count('('));
    let mut square = count(']').saturating_sub(count('['));
    while let Some((last, rest)) = url.split_last() {
        let unopened = match last {
            '.' | ',' | ':' | ';' | '!' | '?' => None,
            ')' if round > 0 => Some(&mut round),
            ']' if square > 0 => Some(&mut square),
            _ => break,
        };
        if let Some(left) = unopened {
            *left = left.saturating_sub(1);
        }
        url = rest;
    }
    url
}

/// Character ranges of the URLs written in `text`.
fn written(text: &[char]) -> impl Iterator<Item = (usize, usize, String)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        while let Some(rest) = text.get(from..).filter(|rest| !rest.is_empty()) {
            let start = from;
            let length = rest
                .iter()
                .position(|ch| ends_url(*ch))
                .unwrap_or(rest.len());
            let word: String = rest.iter().take(length).collect();
            // a scheme may follow other text, as in `see:https://…`
            let Some(at) = ["http://", "https://"]
                .iter()
                .filter_map(|scheme| word.to_ascii_lowercase().find(scheme))
                .min()
            else {
                from = start.saturating_add(length).saturating_add(1);
                continue;
            };
            let skipped = word.get(..at).map_or(0, |head| head.chars().count());
            from = start.saturating_add(length).saturating_add(1);
            let chars = trimmed(rest.get(skipped..length).unwrap_or_default());
            let url: String = chars.iter().collect();
            // a bare scheme names nowhere
            if url
                .split_once("://")
                .is_some_and(|(_, host)| !host.is_empty())
            {
                let begin = start.saturating_add(skipped);
                return Some((begin, begin.saturating_add(chars.len()), url));
            }
        }
        None
    })
}

fn wraps(grid: &Grid<Cell>, line: Line) -> bool {
    let last = Column(grid.columns().saturating_sub(1));
    grid[line][last].flags.contains(Flags::WRAPLINE)
}

fn push(links: &mut Vec<Link>, glyph: &Glyph, url: &Arc<str>) {
    let Some(row) = glyph.row else {
        return;
    };
    let end = glyph.column.saturating_add(glyph.width);
    match links.last_mut() {
        // a combining mark ends where its base character did
        Some(last)
            if last.row == row
                && (last.end_column == glyph.column || last.end_column == end)
                && last.url == *url =>
        {
            last.end_column = end;
        }
        _ => links.push(Link {
            row,
            start_column: glyph.column,
            end_column: end,
            url: Arc::clone(url),
        }),
    }
}

/// The links of one logical line: its hyperlinks, then the URLs written where there is none.
fn line_links(glyphs: &[Glyph], hyper: &[Option<Arc<str>>], links: &mut Vec<Link>) {
    for (glyph, url) in glyphs.iter().zip(hyper) {
        if let Some(url) = url {
            push(links, glyph, url);
        }
    }
    let text: Vec<char> = glyphs.iter().map(|glyph| glyph.ch).collect();
    for (start, end, url) in written(&text) {
        let url: Arc<str> = url.into();
        for (glyph, hyper) in glyphs.iter().zip(hyper).take(end).skip(start) {
            if hyper.is_none() {
                push(links, glyph, &url);
            }
        }
    }
}

/// How far past the viewport a wrapped line is followed, so a huge one is not rescanned every frame.
const MAX_WRAPPED_ROWS: usize = 100;

/// Every link a viewport of `rows` shows when scrolled back `offset` lines.
pub(crate) fn visible(grid: &Grid<Cell>, offset: usize, rows: usize) -> Vec<Link> {
    let offset = i32::try_from(offset).unwrap_or(0);
    let top = Line(offset.saturating_neg());
    let height = i32::try_from(rows).unwrap_or(0);
    let bottom = Line(top.0.saturating_add(height).saturating_sub(1)).min(grid.bottommost_line());
    // a URL that began above the viewport is read from where it began
    let mut first = top;
    for _ in 0..MAX_WRAPPED_ROWS {
        if first <= grid.topmost_line() || !wraps(grid, Line(first.0.saturating_sub(1))) {
            break;
        }
        first.0 = first.0.saturating_sub(1);
    }
    let reach = i32::try_from(MAX_WRAPPED_ROWS).unwrap_or(0);
    let last = Line(bottom.0.saturating_add(reach)).min(grid.bottommost_line());

    let mut links = Vec::new();
    let mut glyphs = Vec::new();
    let mut hyper = Vec::new();
    let mut line = first;
    while line <= bottom || (line <= last && !glyphs.is_empty()) {
        let row = usize::try_from(line.0.saturating_add(offset))
            .ok()
            .filter(|row| *row < rows);
        for column in 0..grid.columns() {
            let cell = &grid[line][Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            let target: Option<Arc<str>> = cell
                .hyperlink()
                .filter(|link| !hidden && web(link.uri()))
                .map(|link| Arc::from(link.uri()));
            // combining marks are part of the URL the cell shows
            let marks = cell.zerowidth().filter(|_| !hidden).unwrap_or_default();
            let base = if hidden { ' ' } else { cell.c };
            for ch in std::iter::once(base).chain(marks.iter().copied()) {
                glyphs.push(Glyph {
                    row,
                    column,
                    width,
                    ch,
                });
                hyper.push(target.clone());
            }
        }
        if !wraps(grid, line) || line >= last {
            line_links(&glyphs, &hyper, &mut links);
            glyphs.clear();
            hyper.clear();
        }
        line.0 = line.0.saturating_add(1);
    }
    links
}
