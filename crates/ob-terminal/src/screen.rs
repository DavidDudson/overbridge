use std::fmt;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{ClipboardType, Config, RenderableCursor, Term};
use alacritty_terminal::vte::ansi::{
    Color, CursorShape as EmulatorShape, CursorStyle, NamedColor, Processor, Rgb,
};

use crate::modes::InputModes;
use crate::selection::{
    CellPoint, CellSide, Range, ScrollBy, Scrollback, SelectionKind, highlights,
};
use crate::snapshot::{Cursor, CursorShape, Intensity, Paint, Run, Snapshot, Style};

const DEFAULT_SCROLLBACK_LINES: usize = 10_000;
/// Per scroll request, so a huge delta cannot overflow the emulator's offset arithmetic.
const MAX_SCROLL_LINES: i32 = 65_535;
/// When nobody polls, the oldest go first.
const MAX_PENDING_NOTICES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenConfig {
    pub scrollback_lines: usize,
}

impl Default for ScreenConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Title(String),
    ResetTitle,
    Bell,
    /// Write back to the program, such as the answer to a device attributes query.
    Reply(Vec<u8>),
    /// OSC 52. Only copying is honoured; a program cannot read the clipboard.
    Clipboard {
        target: ClipboardTarget,
        text: String,
    },
    /// OSC 4, 10, 11 or 12; answer with [`ColorQuery::reply`].
    ColorRequest(ColorQuery),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardTarget {
    Clipboard,
    /// Where the platform has one.
    Primary,
}

#[derive(Clone)]
pub struct ColorQuery {
    index: usize,
    format: Arc<dyn Fn(Rgb) -> String + Send + Sync>,
}

impl ColorQuery {
    /// 0 to 255 the palette, 256 the foreground, 257 the background, 258 the cursor.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    #[must_use]
    pub fn reply(&self, red: u8, green: u8, blue: u8) -> Vec<u8> {
        (self.format)(Rgb {
            r: red,
            g: green,
            b: blue,
        })
        .into_bytes()
    }
}

impl fmt::Debug for ColorQuery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ColorQuery")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ColorQuery {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl Eq for ColorQuery {}

struct Sink(Sender<Event>);

impl EventListener for Sink {
    fn send_event(&self, event: Event) {
        drop(self.0.send(event));
    }
}

struct GridSize {
    columns: usize,
    rows: usize,
}

impl GridSize {
    fn new(columns: usize, rows: usize) -> Self {
        Self {
            columns: columns.max(1),
            rows: rows.max(1),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

pub struct Screen {
    term: Term<Sink>,
    parser: Processor,
    events: Receiver<Event>,
    notices: Vec<Notice>,
    columns: usize,
    rows: usize,
}

impl fmt::Debug for Screen {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Screen")
            .field("columns", &self.columns)
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

impl Screen {
    /// A zero size is raised to one.
    #[must_use]
    pub fn new(columns: usize, rows: usize, config: ScreenConfig) -> Self {
        let size = GridSize::new(columns, rows);
        let (sender, events) = channel();
        let emulator = Config {
            scrolling_history: config.scrollback_lines,
            kitty_keyboard: true,
            default_cursor_style: CursorStyle {
                shape: EmulatorShape::Beam,
                blinking: true,
            },
            ..Config::default()
        };
        Self {
            term: Term::new(emulator, &size, Sink(sender)),
            parser: Processor::new(),
            events,
            notices: Vec::new(),
            columns: size.columns,
            rows: size.rows,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
        self.collect_notices();
    }

    fn collect_notices(&mut self) {
        self.notices
            .extend(self.events.try_iter().filter_map(notice_of));
        while self.notices.len() > MAX_PENDING_NOTICES {
            let oldest = self
                .notices
                .iter()
                .position(|notice| !matches!(notice, Notice::Reply(_)))
                .unwrap_or(0);
            self.notices.remove(oldest);
        }
    }

    /// When to apply a held synchronized update (mode 2026) even if its end never came; none when nothing is held.
    /// Call [`Screen::flush_sync_due`] once it has passed.
    #[must_use]
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// True when it applied one.
    pub fn flush_sync_due(&mut self, now: Instant) -> bool {
        let due = self.sync_deadline().is_some_and(|deadline| deadline <= now);
        if due {
            self.parser.stop_sync(&mut self.term);
            self.collect_notices();
        }
        due
    }

    /// Reflows the content; a zero size is raised to one.
    pub fn resize(&mut self, columns: usize, rows: usize) {
        let size = GridSize::new(columns, rows);
        self.columns = size.columns;
        self.rows = size.rows;
        self.term.resize(size);
    }

    /// Since the last call, oldest first.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    #[must_use]
    pub fn input_modes(&self) -> InputModes {
        InputModes::from_term(*self.term.mode())
    }

    /// Move it with [`Screen::update_selection`].
    pub fn begin_selection(&mut self, kind: SelectionKind, point: CellPoint, side: CellSide) {
        let kind = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
            SelectionKind::Block => SelectionType::Block,
        };
        let grid_point = self.grid_point(point);
        self.term.selection = Some(Selection::new(kind, grid_point, side_of(side)));
    }

    /// Nothing happens without a selection.
    pub fn update_selection(&mut self, point: CellPoint, side: CellSide) {
        let grid_point = self.grid_point(point);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(grid_point, side_of(side));
        }
    }

    pub const fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// Rows join with line feeds, a wrapped line does not break, and trailing blanks are trimmed.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Output that arrives while scrolled back does not move the viewport.
    pub fn scroll(&mut self, by: ScrollBy) {
        self.term.scroll_display(match by {
            ScrollBy::Lines(lines) => {
                Scroll::Delta(lines.clamp(-MAX_SCROLL_LINES, MAX_SCROLL_LINES))
            }
            ScrollBy::PageUp => Scroll::PageUp,
            ScrollBy::PageDown => Scroll::PageDown,
            ScrollBy::Top => Scroll::Top,
            ScrollBy::Bottom => Scroll::Bottom,
        });
    }

    #[must_use]
    pub fn scrollback(&self) -> Scrollback {
        Scrollback {
            offset: self.term.grid().display_offset(),
            history: self.term.history_size(),
        }
    }

    fn grid_point(&self, point: CellPoint) -> Point {
        let row = point.row.min(self.rows.saturating_sub(1));
        let column = point.column.min(self.columns.saturating_sub(1));
        let line = i32::try_from(row)
            .unwrap_or(0)
            .saturating_sub(i32::try_from(self.term.grid().display_offset()).unwrap_or(0));
        Point::new(Line(line), Column(column))
    }

    fn selection_highlights(&self, offset: usize) -> Vec<crate::selection::Highlight> {
        let Some(range) = self
            .term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&self.term))
        else {
            return Vec::new();
        };
        highlights(
            &Range {
                start_line: range.start.line.0,
                start_column: range.start.column.0,
                end_line: range.end.line.0,
                end_column: range.end.column.0,
                block: range.is_block,
            },
            offset,
            self.rows,
            self.columns,
        )
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let content = self.term.renderable_content();
        let style = self.term.cursor_style();
        // terminfo's cnorm sends ?12l, which would otherwise stop the default beam's blink for good
        let blinking = style.blinking || style.shape == EmulatorShape::Beam;
        let mut rows: Vec<Vec<Run>> = vec![Vec::new(); self.rows];
        for cell in content.display_iter {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let Some(row) = viewport_row(cell.point.line.0, content.display_offset)
                .and_then(|row| rows.get_mut(row))
            else {
                continue;
            };
            push_cell(row, cell.point.column.0, &cell);
        }
        for row in &mut rows {
            trim_blank_tail(row);
        }
        Snapshot {
            columns: self.columns,
            rows: self.rows,
            lines: rows,
            cursor: cursor_of(&content.cursor, blinking, content.display_offset, self.rows),
            selection: self.selection_highlights(content.display_offset),
            links: crate::links::visible(self.term.grid(), content.display_offset, self.rows),
            scrollback: self.scrollback(),
        }
    }
}

fn notice_of(event: Event) -> Option<Notice> {
    match event {
        Event::Title(title) => Some(Notice::Title(title)),
        Event::ResetTitle => Some(Notice::ResetTitle),
        Event::Bell => Some(Notice::Bell),
        Event::PtyWrite(text) => Some(Notice::Reply(text.into_bytes())),
        Event::ClipboardStore(kind, text) => Some(Notice::Clipboard {
            target: target_of(kind),
            text,
        }),
        Event::ColorRequest(index, format) => {
            Some(Notice::ColorRequest(ColorQuery { index, format }))
        }
        Event::MouseCursorDirty
        | Event::ClipboardLoad(..)
        | Event::TextAreaSizeRequest(_)
        | Event::CursorBlinkingChange
        | Event::Wakeup
        | Event::Exit
        | Event::ChildExit(_) => None,
    }
}

const fn side_of(side: CellSide) -> Side {
    match side {
        CellSide::Left => Side::Left,
        CellSide::Right => Side::Right,
    }
}

const fn target_of(kind: ClipboardType) -> ClipboardTarget {
    match kind {
        ClipboardType::Clipboard => ClipboardTarget::Clipboard,
        ClipboardType::Selection => ClipboardTarget::Primary,
    }
}

/// None outside the viewport.
fn viewport_row(line: i32, display_offset: usize) -> Option<usize> {
    let offset = i32::try_from(display_offset).ok()?;
    usize::try_from(line.checked_add(offset)?).ok()
}

fn cursor_of(
    cursor: &RenderableCursor,
    blinking: bool,
    display_offset: usize,
    rows: usize,
) -> Option<Cursor> {
    let shape = match cursor.shape {
        EmulatorShape::Block => CursorShape::Block,
        EmulatorShape::Underline => CursorShape::Underline,
        EmulatorShape::Beam => CursorShape::Beam,
        EmulatorShape::HollowBlock => CursorShape::HollowBlock,
        EmulatorShape::Hidden => return None,
    };
    let row = viewport_row(cursor.point.line.0, display_offset).filter(|row| *row < rows)?;
    Some(Cursor {
        row,
        column: cursor.point.column.0,
        shape,
        blinking,
    })
}

fn push_cell(row: &mut Vec<Run>, column: usize, cell: &Cell) {
    let style = style_of(cell);
    let width = if cell.flags.contains(Flags::WIDE_CHAR) {
        2
    } else {
        1
    };
    let glyph = if cell.flags.contains(Flags::HIDDEN) {
        ' '
    } else {
        cell.c
    };
    if let Some(last) = row
        .last_mut()
        .filter(|last| last.style == style && last.column.saturating_add(last.width) == column)
    {
        last.text.push(glyph);
        last.text.extend(cell.zerowidth().into_iter().flatten());
        last.width = last.width.saturating_add(width);
        return;
    }
    let mut text = String::from(glyph);
    text.extend(cell.zerowidth().into_iter().flatten());
    row.push(Run {
        column,
        width,
        text,
        style,
    });
}

/// So an empty row has no runs.
fn trim_blank_tail(row: &mut Vec<Run>) {
    while let Some(last) = row
        .last_mut()
        .filter(|last| last.style.is_invisible_blank())
    {
        let kept = last.text.trim_end_matches(' ').len();
        let removed = last
            .text
            .chars()
            .count()
            .saturating_sub(last.text.get(..kept).map_or(0, |text| text.chars().count()));
        last.text.truncate(kept);
        last.width = last.width.saturating_sub(removed);
        if !last.text.is_empty() {
            break;
        }
        row.pop();
    }
}

const fn style_of(cell: &Cell) -> Style {
    let (foreground, background) = if cell.flags.contains(Flags::INVERSE) {
        (paint(cell.bg), paint(cell.fg))
    } else {
        (paint(cell.fg), paint(cell.bg))
    };
    Style {
        foreground,
        background,
        intensity: intensity_of(cell.flags),
        italic: cell.flags.contains(Flags::ITALIC),
        underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
        strikethrough: cell.flags.contains(Flags::STRIKEOUT),
    }
}

const fn intensity_of(flags: Flags) -> Intensity {
    match (flags.contains(Flags::BOLD), flags.contains(Flags::DIM)) {
        (true, false) => Intensity::Bold,
        (false, true) => Intensity::Dim,
        (true, true) | (false, false) => Intensity::Normal,
    }
}

const fn paint(color: Color) -> Paint {
    match color {
        Color::Named(named) => named_paint(named),
        Color::Indexed(index) => Paint::Indexed(index),
        Color::Spec(rgb) => Paint::Rgb {
            red: rgb.r,
            green: rgb.g,
            blue: rgb.b,
        },
    }
}

const fn named_paint(named: NamedColor) -> Paint {
    match named {
        NamedColor::Black | NamedColor::DimBlack => Paint::Indexed(0),
        NamedColor::Red | NamedColor::DimRed => Paint::Indexed(1),
        NamedColor::Green | NamedColor::DimGreen => Paint::Indexed(2),
        NamedColor::Yellow | NamedColor::DimYellow => Paint::Indexed(3),
        NamedColor::Blue | NamedColor::DimBlue => Paint::Indexed(4),
        NamedColor::Magenta | NamedColor::DimMagenta => Paint::Indexed(5),
        NamedColor::Cyan | NamedColor::DimCyan => Paint::Indexed(6),
        NamedColor::White | NamedColor::DimWhite => Paint::Indexed(7),
        NamedColor::BrightBlack => Paint::Indexed(8),
        NamedColor::BrightRed => Paint::Indexed(9),
        NamedColor::BrightGreen => Paint::Indexed(10),
        NamedColor::BrightYellow => Paint::Indexed(11),
        NamedColor::BrightBlue => Paint::Indexed(12),
        NamedColor::BrightMagenta => Paint::Indexed(13),
        NamedColor::BrightCyan => Paint::Indexed(14),
        NamedColor::BrightWhite => Paint::Indexed(15),
        NamedColor::Background => Paint::Background,
        NamedColor::Foreground
        | NamedColor::BrightForeground
        | NamedColor::DimForeground
        | NamedColor::Cursor => Paint::Foreground,
    }
}
