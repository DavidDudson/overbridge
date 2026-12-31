use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, ExternalPaths, FocusHandle,
    Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollEvent,
    SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, Task,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill,
    prelude::FluentBuilder as _, px, rgb,
};
use ob_gui_api::metrics::{motion, radius, space, text};
use ob_terminal::{
    CellPoint, CellSide, Cursor, CursorShape, Intensity, KeyEvent, KeyKind, Modifiers,
    MouseButton as TermButton, Paint, Run, Snapshot, Style,
};

use crate::boxdraw;
use crate::cursor::{self, Phase};
use crate::grid::{Metrics, advance_cells};
use crate::hint::Hint;
use crate::incoming;
use crate::keys::{Shortcut, key_event, shortcut};
use crate::palette::Palette;

#[derive(Debug, Clone)]
pub struct TerminalConfig {
    pub font_family: SharedString,
    /// For glyphs the main font lacks (symbols, emoji, CJK).
    pub fallbacks: Vec<String>,
    /// Pixels.
    pub font_size: f32,
    /// Pixels.
    pub line_height: f32,
    /// Only for a pane that runs an editor.
    pub ligatures: bool,
    /// Whether a focused cursor may blink.
    pub cursor_blink: bool,
    pub palette: Palette,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            font_family: SharedString::from("monospace"),
            fallbacks: [
                "Noto Sans Symbols 2",
                "Noto Sans CJK JP",
                "Noto Color Emoji",
                "DejaVu Sans",
            ]
            .map(str::to_owned)
            .to_vec(),
            font_size: 13.0,
            line_height: 20.0,
            ligatures: false,
            cursor_blink: true,
            palette: Palette::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Drag,
    Up,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    /// Encode with `ob_terminal::encode_key`.
    Key(KeyEvent),
    /// Committed by the input method; write as typed text.
    Text(String),
    /// From the clipboard; encode with `ob_terminal::encode_paste`.
    Paste(String),
    /// Copy the selection, if there is one.
    Copy,
    Resize {
        columns: u16,
        rows: u16,
    },
    Pointer {
        phase: PointerPhase,
        button: TermButton,
        cell: CellPoint,
        side: CellSide,
        modifiers: Modifiers,
        /// One for a plain press.
        clicks: usize,
    },
    /// Positive lines scroll down.
    Scroll {
        lines: i32,
        cell: CellPoint,
        modifiers: Modifiers,
    },
}

type Sink = Box<dyn FnMut(TerminalEvent)>;

#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    top: f32,
    cell_width: f32,
    cell_height: f32,
}

fn cells(count: usize) -> f32 {
    u16::try_from(count).map_or_else(|_| f32::from(u16::MAX), f32::from)
}

const fn rect(left: f32, top: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds {
        origin: Point {
            x: px(left),
            y: px(top),
        },
        size: gpui::Size {
            width: px(width),
            height: px(height),
        },
    }
}

impl Frame {
    fn bounds(&self, row: usize, column: usize, width: usize) -> Bounds<Pixels> {
        rect(
            cells(column).mul_add(self.cell_width, self.left),
            cells(row).mul_add(self.cell_height, self.top),
            cells(width) * self.cell_width,
            self.cell_height,
        )
    }

    fn origin(&self, row: usize, column: usize) -> Point<Pixels> {
        self.bounds(row, column, 1).origin
    }
}

pub struct TerminalView {
    focus: FocusHandle,
    snapshot: Snapshot,
    config: TerminalConfig,
    metrics: Metrics,
    bounds: Bounds<Pixels>,
    grid: (u16, u16),
    preedit: String,
    /// So a move inside the same half cell is not reported again.
    last_drag: Option<(CellPoint, CellSide)>,
    /// Some only while a focused cursor blinks; dropping it stops the timer.
    blink: Option<Blink>,
    /// Shift as held at the press, for the whole gesture: letting go early still ends a selection.
    pressed_shift: bool,
    /// A left press here has not been released yet.
    pressed: bool,
    /// Trackpad pixels short of a whole row.
    scroll_carry: f32,
    /// The key a chord took, whose release the program must not see either.
    chord_key: Option<String>,
    /// A left press on a link with a modifier that opens it, until its release.
    link_press: Option<LinkPress>,
    /// The cell under the pointer while such a modifier is held.
    pointed: Option<CellPoint>,
    hint: Hint,
    sink: Sink,
}

struct LinkPress {
    cell: CellPoint,
    url: Arc<str>,
    /// The program and the selection see none of the gesture. Shift is left to select by dragging.
    taken: bool,
}

/// Held, they make a left click open the link under it, also in a program that reads the mouse.
const fn opens_links(modifiers: gpui::Modifiers) -> bool {
    modifiers.control || modifiers.platform || modifiers.shift
}

struct Blink {
    phase: Phase,
    _timer: Task<()>,
}

impl TerminalView {
    /// `sink` runs inside the view's own update (a `Resize` arrives during paint), so it must not update this view:
    /// queue the event and act on it later.
    pub fn new(
        cx: &mut Context<'_, Self>,
        config: TerminalConfig,
        sink: impl FnMut(TerminalEvent) + 'static,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            snapshot: Snapshot {
                columns: 0,
                rows: 0,
                lines: Vec::new(),
                cursor: None,
                selection: Vec::new(),
                links: Vec::new(),
                scrollback: ob_terminal::Scrollback {
                    offset: 0,
                    history: 0,
                },
            },
            config,
            metrics: Metrics {
                cell_width: 8.0,
                cell_height: 17.0,
            },
            bounds: Bounds::default(),
            grid: (0, 0),
            preedit: String::new(),
            last_drag: None,
            blink: None,
            pressed_shift: false,
            pressed: false,
            scroll_carry: 0.0,
            chord_key: None,
            link_press: None,
            pointed: None,
            hint: Hint::default(),
            sink: Box::new(sink),
        }
    }

    #[must_use]
    pub const fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The rows the next paint draws, as plain text.
    #[must_use]
    pub fn text(&self) -> Vec<String> {
        self.snapshot.text().collect()
    }

    /// From the next frame.
    pub const fn set_palette(&mut self, palette: Palette) {
        self.config.palette = palette;
    }

    pub fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<'_, Self>) {
        self.snapshot = snapshot;
        cx.notify();
    }

    /// The cursor to draw this frame, starting or stopping the blink to match.
    fn cursor_now(&mut self, window: &Window, cx: &Context<'_, Self>) -> Option<Cursor> {
        let cursor = self.snapshot.cursor?;
        let focused = self.focus.is_focused(window) && window.is_window_active();
        if focused && cursor.blinking && self.config.cursor_blink {
            match &mut self.blink {
                Some(blink) => blink.phase = blink.phase.painted(),
                None => {
                    self.blink = Some(Blink {
                        phase: Phase::START,
                        _timer: blink_timer(cx),
                    });
                }
            }
        } else {
            self.blink = None;
        }
        let phase = self.blink.as_ref().map(|blink| blink.phase);

        cursor::drawn(cursor.shape, focused, phase).map(|shape| Cursor { shape, ..cursor })
    }

    /// False once the blink is over.
    fn blink_tick(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let next = self
            .blink
            .take()
            .and_then(|blink| blink.phase.ticked().map(|phase| Blink { phase, ..blink }));
        self.blink = next;
        if self.blink.is_some() {
            cx.notify();
        }
        self.blink.is_some()
    }

    /// Shows the "Copied" hint for a moment.
    pub fn copied(&mut self, cx: &mut Context<'_, Self>) {
        let ticket = self.hint.flash();
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(u64::from(motion::COPIED_MS)))
                .await;
            // the pane may be gone by now
            view.update(cx, |view, cx| view.expire_hint(ticket, cx))
                .unwrap_or_default();
        })
        .detach();
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) const fn hint_shown(&self) -> bool {
        self.hint.shown()
    }

    fn expire_hint(&mut self, ticket: u64, cx: &mut Context<'_, Self>) {
        if self.hint.expire(ticket) {
            cx.notify();
        }
    }

    fn emit(&mut self, event: TerminalEvent) {
        (self.sink)(event);
    }

    fn measure(&mut self, bounds: Bounds<Pixels>, window: &Window) -> Frame {
        let font_size = px(self.config.font_size);
        let system = window.text_system();
        let font_id = system.resolve_font(&face(&self.config, &Style::PLAIN));
        let cell_width = f32::from(system.em_advance(font_id, font_size).unwrap_or(px(8.0)));
        let cell_height = self.config.line_height;
        self.metrics = Metrics {
            cell_width,
            cell_height,
        };
        self.bounds = bounds;
        let grid = self
            .metrics
            .grid(f32::from(bounds.size.width), f32::from(bounds.size.height));
        if grid != self.grid {
            self.grid = grid;
            self.emit(TerminalEvent::Resize {
                columns: grid.0,
                rows: grid.1,
            });
        }
        Frame {
            left: f32::from(bounds.origin.x),
            top: f32::from(bounds.origin.y),
            cell_width,
            cell_height,
        }
    }

    fn cell_at(&self, position: Point<Pixels>) -> (CellPoint, CellSide) {
        self.metrics.cell_at(
            f32::from(position.x) - f32::from(self.bounds.origin.x),
            f32::from(position.y) - f32::from(self.bounds.origin.y),
            usize::from(self.grid.0),
            usize::from(self.grid.1),
        )
    }

    fn link_at(&self, cell: CellPoint) -> Option<&Arc<str>> {
        self.snapshot
            .links
            .iter()
            .find(|link| {
                link.row == cell.row && (link.start_column..link.end_column).contains(&cell.column)
            })
            .map(|link| &link.url)
    }

    /// The link to underline.
    fn pointed_link(&self) -> Option<&Arc<str>> {
        self.pointed.and_then(|cell| self.link_at(cell))
    }

    fn point(&mut self, cell: Option<CellPoint>, cx: &mut Context<'_, Self>) {
        let before = self.pointed_link().cloned();
        self.pointed = cell;
        if before.as_ref() != self.pointed_link() {
            cx.notify();
        }
    }

    /// True when the event is a link's and goes no further. Opens on a release where the press was.
    fn link_gesture(
        &mut self,
        phase: PointerPhase,
        (position, modifiers, clicks): (Point<Pixels>, gpui::Modifiers, usize),
        cx: &App,
    ) -> bool {
        let (cell, _) = self.cell_at(position);
        // `cell_at` clamps, so a position off the grid would name the edge cell
        let inside = self.bounds.contains(&position);
        match phase {
            PointerPhase::Down => {
                self.link_press = self
                    .link_at(cell)
                    .filter(|_| inside && clicks == 1 && opens_links(modifiers))
                    .map(|url| LinkPress {
                        cell,
                        url: Arc::clone(url),
                        taken: !modifiers.shift,
                    });
                self.link_press.as_ref().is_some_and(|press| press.taken)
            }
            PointerPhase::Drag => {
                let taken = self.link_press.as_ref().is_some_and(|press| press.taken);
                if !taken
                    && self
                        .link_press
                        .as_ref()
                        .is_some_and(|press| press.cell != cell)
                {
                    self.link_press = None;
                }
                taken
            }
            PointerPhase::Up => self.link_press.take().is_some_and(|press| {
                if inside && press.cell == cell {
                    cx.open_url(&press.url);
                }
                press.taken
            }),
        }
    }

    /// False when the terminal has no use for the key.
    fn key(&mut self, keystroke: &gpui::Keystroke, kind: KeyKind, cx: &App) -> bool {
        // by key alone: control or shift may be let go first
        let taken = self.chord_key.as_ref() == Some(&keystroke.key);
        if kind == KeyKind::Release && taken {
            self.chord_key = None;
            return true;
        }
        if kind != KeyKind::Release
            && let Some(chord) = shortcut(keystroke, cfg!(target_os = "macos"))
        {
            self.chord_key = Some(keystroke.key.clone());
            self.chord(chord, cx);
            return true;
        }
        key_event(keystroke, kind).is_some_and(|event| {
            self.emit(TerminalEvent::Key(event));
            true
        })
    }

    fn chord(&mut self, chord: Shortcut, cx: &App) {
        match chord {
            Shortcut::Copy => self.emit(TerminalEvent::Copy),
            Shortcut::Paste => {
                let item = cx.read_from_clipboard();
                if let Some(event) = item.as_ref().and_then(incoming::of_clipboard) {
                    self.emit(event);
                }
            }
        }
    }

    fn dropped(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<'_, Self>) {
        window.focus(&self.focus, cx);
        if let Some(event) = incoming::of_paths(files.paths()) {
            self.emit(event);
        }
    }

    fn pointer(
        &mut self,
        (phase, button): (PointerPhase, MouseButton),
        position: Point<Pixels>,
        modifiers: gpui::Modifiers,
        clicks: usize,
    ) {
        let Some(button) = terminal_button(button) else {
            return;
        };
        // the shift of the left gesture, which another button must not change
        let mut shift = modifiers.shift;
        if button == TermButton::Left {
            if phase == PointerPhase::Down {
                self.pressed = true;
                self.pressed_shift = shift;
            } else if !self.pressed {
                // pressed elsewhere: not a selection of ours
                return;
            }
            shift = self.pressed_shift;
            self.pressed = phase != PointerPhase::Up;
        }
        let (cell, side) = self.cell_at(position);
        if phase == PointerPhase::Drag {
            if self.last_drag == Some((cell, side)) {
                return;
            }
            self.last_drag = Some((cell, side));
        } else {
            self.last_drag = None;
        }
        let modifiers = gpui::Modifiers { shift, ..modifiers };
        self.emit(TerminalEvent::Pointer {
            phase,
            button,
            cell,
            side,
            modifiers: crate::keys::modifiers_of(modifiers),
            clicks,
        });
    }

    fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        window.focus(&self.focus, cx);
        if event.button == MouseButton::Left
            && self.link_gesture(
                PointerPhase::Down,
                (event.position, event.modifiers, event.click_count),
                cx,
            )
        {
            return;
        }
        self.pointer(
            (PointerPhase::Down, event.button),
            event.position,
            event.modifiers,
            event.click_count,
        );
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<'_, Self>) {
        if event.button == MouseButton::Left
            && self.link_gesture(
                PointerPhase::Up,
                (event.position, event.modifiers, event.click_count),
                cx,
            )
        {
            return;
        }
        self.pointer(
            (PointerPhase::Up, event.button),
            event.position,
            event.modifiers,
            event.click_count,
        );
    }

    fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let inside = self.bounds.contains(&event.position);
        let cell = (inside && opens_links(event.modifiers)).then(|| self.cell_at(event.position).0);
        self.point(cell, cx);
        if event.pressed_button == Some(MouseButton::Left)
            && self.link_gesture(PointerPhase::Drag, (event.position, event.modifiers, 1), cx)
        {
            return;
        }
        if let Some(button) = event.pressed_button {
            self.pointer(
                (PointerPhase::Drag, button),
                event.position,
                event.modifiers,
                1,
            );
        }
    }

    fn scroll(&mut self, event: &ScrollEvent, _window: &mut Window, _cx: &mut Context<'_, Self>) {
        let delta = event.delta.pixel_delta(px(self.metrics.cell_height));
        let pixels = f32::from(delta.y);
        let lines = if event.delta.precise() {
            let (lines, carry) = self.metrics.rows_of_pixels(self.scroll_carry, pixels);
            self.scroll_carry = carry;
            lines
        } else {
            self.metrics.lines_of(pixels)
        };
        if lines != 0 {
            let (cell, _) = self.cell_at(event.position);
            self.emit(TerminalEvent::Scroll {
                lines,
                cell,
                modifiers: crate::keys::modifiers_of(event.modifiers),
            });
        }
    }
}

const fn terminal_button(button: MouseButton) -> Option<TermButton> {
    match button {
        MouseButton::Left => Some(TermButton::Left),
        MouseButton::Middle => Some(TermButton::Middle),
        MouseButton::Right => Some(TermButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

fn blink_timer(cx: &Context<'_, TerminalView>) -> Task<()> {
    cx.spawn(async move |view, cx| {
        loop {
            cx.background_executor().timer(cursor::HALF_PERIOD).await;
            let on = view.update(cx, TerminalView::blink_tick);
            if !on.unwrap_or(false) {
                break;
            }
        }
    })
}

fn color(palette: &Palette, paint: Paint) -> Hsla {
    Hsla::from(rgb(palette.resolve(paint)))
}

/// Without ligatures the terminal shows the exact characters.
fn face(config: &TerminalConfig, style: &Style) -> Font {
    Font {
        family: config.font_family.clone(),
        features: if config.ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        },
        fallbacks: Some(FontFallbacks::from_fonts(config.fallbacks.clone())),
        weight: if style.intensity == Intensity::Bold {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
    }
}

fn text_run(view: &TerminalView, text: &str, style: &Style) -> TextRun {
    let mut text_color = color(&view.config.palette, style.foreground);
    if style.intensity == Intensity::Dim {
        text_color.a *= 0.6;
    }
    TextRun {
        len: text.len(),
        font: face(&view.config, style),
        color: text_color,
        background_color: None,
        underline: style.underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(text_color),
            wavy: false,
        }),
        strikethrough: style.strikethrough.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(text_color),
        }),
    }
}

fn paint_backgrounds(view: &TerminalView, frame: Frame, window: &mut Window) {
    let palette = &view.config.palette;
    for (row, runs) in view.snapshot.lines.iter().enumerate() {
        for run in runs
            .iter()
            .filter(|run| run.style.background != Paint::Background)
        {
            window.paint_quad(fill(
                frame.bounds(row, run.column, run.width),
                rgb(palette.resolve(run.style.background)),
            ));
        }
    }
    for highlight in &view.snapshot.selection {
        let width = highlight.end_column.saturating_sub(highlight.start_column);
        window.paint_quad(fill(
            frame.bounds(highlight.row, highlight.start_column, width),
            rgb(palette.selection),
        ));
    }
}

/// Underlines every stretch of the link under the pointer.
fn paint_pointed_link(view: &TerminalView, frame: Frame, window: &mut Window) {
    let Some(url) = view.pointed_link() else {
        return;
    };
    for link in view.snapshot.links.iter().filter(|link| link.url == *url) {
        let cells = frame.bounds(
            link.row,
            link.start_column,
            link.end_column.saturating_sub(link.start_column),
        );
        let line = rect(
            f32::from(cells.origin.x),
            f32::from(cells.origin.y) + frame.cell_height - 2.0,
            f32::from(cells.size.width),
            1.0,
        );
        window.paint_quad(fill(line, rgb(view.config.palette.foreground)));
    }
}

fn paint_cursor(view: &TerminalView, frame: Frame, cursor: Cursor, window: &mut Window) {
    let cell = frame.bounds(cursor.row, cursor.column, 1);
    let (left, top) = (f32::from(cell.origin.x), f32::from(cell.origin.y));
    let (width, height) = (frame.cell_width, frame.cell_height);
    let mut paint = Hsla::from(rgb(view.config.palette.cursor));
    if cursor.shape == CursorShape::Block {
        paint.a = 0.55;
    }
    let thin = 2.0;
    let quads = match cursor.shape {
        CursorShape::Block => vec![cell],
        CursorShape::Underline => vec![rect(left, top + height - thin, width, thin)],
        CursorShape::Beam => vec![rect(left, top, thin, height)],
        CursorShape::HollowBlock => vec![
            rect(left, top, width, 1.0),
            rect(left, top + height - 1.0, width, 1.0),
            rect(left, top, 1.0, height),
            rect(left + width - 1.0, top, 1.0, height),
        ],
    };
    for quad in quads {
        window.paint_quad(fill(quad, paint));
    }
}

#[derive(Clone, Copy)]
struct Place {
    frame: Frame,
    row: usize,
    /// Painted under each glyph's cells first.
    backdrop: Option<u32>,
    /// Place each character by its measured cells even when the run has no wide ones.
    per_char: bool,
}

/// Keeps glyphs on the cell grid: a single-cell run forces each glyph to the cell width, so fallback fonts do not
/// drift; a run with wide characters places each by the cells its glyph measures.
fn paint_run(view: &TerminalView, place: Place, run: &Run, window: &mut Window, cx: &mut App) {
    let Place {
        frame,
        row,
        backdrop,
        per_char,
    } = place;
    let font_size = px(view.config.font_size);
    let uniform = !per_char && run.width == run.text.chars().count();
    let mut column = run.column;
    let pieces: Vec<String> = if uniform {
        vec![run.text.clone()]
    } else {
        run.text.chars().map(String::from).collect()
    };
    for piece in pieces {
        let origin = frame.origin(row, column);
        let shaped = window.text_system().shape_line(
            SharedString::from(piece.clone()),
            font_size,
            &[text_run(view, &piece, &run.style)],
            uniform.then_some(px(frame.cell_width)),
        );
        let advance = if uniform {
            run.width
        } else {
            advance_cells(f32::from(shaped.width), frame.cell_width)
        };
        if let Some(color) = backdrop {
            window.paint_quad(fill(frame.bounds(row, column, advance), rgb(color)));
        }
        shaped
            .paint(
                origin,
                px(frame.cell_height),
                TextAlign::Left,
                None,
                window,
                cx,
            )
            .unwrap_or_default();
        column = column.saturating_add(advance);
    }
}

/// Returns the run with those characters blanked for the font, or none when it has none.
fn paint_box_drawing(
    view: &TerminalView,
    place: Place,
    run: &Run,
    window: &mut Window,
) -> Option<Run> {
    if run.width != run.text.chars().count()
        || !run.text.chars().any(|ch| boxdraw::arms(ch).is_some())
    {
        return None;
    }
    let frame = place.frame;
    let light = (frame.cell_width / 8.0).round().max(1.0);
    let paint = color(&view.config.palette, run.style.foreground);
    let mut blanked = String::with_capacity(run.text.len());
    for (offset, ch) in run.text.chars().enumerate() {
        let Some(arms) = boxdraw::arms(ch) else {
            blanked.push(ch);
            continue;
        };
        blanked.push(' ');
        let origin = frame.origin(place.row, run.column.saturating_add(offset));
        for (left, top, width, height) in
            boxdraw::quads(arms, (frame.cell_width, frame.cell_height), light)
        {
            let bounds = rect(
                f32::from(origin.x) + left,
                f32::from(origin.y) + top,
                width,
                height,
            );
            window.paint_quad(fill(bounds, paint));
        }
    }
    Some(Run {
        text: blanked,
        ..run.clone()
    })
}

fn paint_preedit(
    view: &TerminalView,
    frame: Frame,
    cursor: Cursor,
    window: &mut Window,
    cx: &mut App,
) {
    if view.preedit.is_empty() {
        return;
    }
    let style = Style {
        underline: true,
        ..Style::PLAIN
    };
    let width = view.preedit.chars().count();
    let run = Run {
        column: cursor.column,
        width,
        text: view.preedit.clone(),
        style,
    };
    let place = Place {
        frame,
        row: cursor.row,
        backdrop: Some(view.config.palette.background),
        per_char: true,
    };
    paint_run(view, place, &run, window, cx);
}

fn paint(
    view: &mut TerminalView,
    frame: Frame,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut Context<'_, TerminalView>,
) {
    let drawn = view.cursor_now(window, cx);
    window.paint_quad(fill(bounds, rgb(view.config.palette.background)));
    paint_backgrounds(view, frame, window);
    for (row, runs) in view.snapshot.lines.iter().enumerate() {
        let place = Place {
            frame,
            row,
            backdrop: None,
            per_char: false,
        };
        for run in runs {
            let drawn = paint_box_drawing(view, place, run, window);
            paint_run(view, place, drawn.as_ref().unwrap_or(run), window, cx);
        }
    }
    paint_pointed_link(view, frame, window);
    if let Some(cursor) = drawn {
        paint_cursor(view, frame, cursor, window);
    }
    if let Some(cursor) = view.snapshot.cursor {
        paint_preedit(view, frame, cursor, window, cx);
    }
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let view = cx.entity();
        let paint_view = view.clone();
        div()
            .relative()
            .size_full()
            .px(px(f32::from(space::S12)))
            .py(px(f32::from(space::S8)))
            .bg(rgb(self.config.palette.background))
            .id("terminal")
            // moves stop arriving off the pane, so the underline is cleared here
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                if !hovered {
                    this.point(None, cx);
                }
            }))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                let kind = if event.is_held {
                    KeyKind::Repeat
                } else {
                    KeyKind::Press
                };
                if this.key(&event.keystroke, kind, cx) {
                    // the next paint starts a new blink, lit
                    this.blink = None;
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _window, cx| {
                if this.key(&event.keystroke, KeyKind::Release, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            // the modifier may go down or up while the pointer rests on a link
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
                let position = window.mouse_position();
                let inside = this.bounds.contains(&position);
                let cell = (inside && opens_links(event.modifiers)).then(|| this.cell_at(position).0);
                this.point(cell, cx);
            }))
            .when(self.pointed_link().is_some(), gpui::Styled::cursor_pointer)
            .on_scroll(cx.listener(Self::scroll))
            .on_drop(cx.listener(Self::dropped))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        view.update(cx, |this, _cx| this.measure(bounds, window))
                    },
                    move |bounds, frame, window, cx| {
                        let focus = paint_view.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, paint_view.clone()),
                            cx,
                        );
                        paint_view.update(cx, |this, cx| paint(this, frame, bounds, window, cx));
                    },
                )
                .size_full(),
            )
            .children(self.hint.shown().then(|| copied_hint(&self.config.palette)))
    }
}

/// Over the top right corner; takes neither focus nor room from the grid.
fn copied_hint(palette: &Palette) -> impl IntoElement {
    div()
        .absolute()
        .top(px(f32::from(space::S8)))
        .right(px(f32::from(space::S12)))
        .px(px(f32::from(space::S8)))
        .py(px(f32::from(space::S4)))
        .rounded(px(f32::from(radius::CONTROL)))
        .bg(rgb(palette.selection))
        .text_color(rgb(palette.foreground))
        .text_size(px(f32::from(text::CAPTION.size)))
        .line_height(px(f32::from(text::CAPTION.line_height)))
        .child("Copied")
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.preedit.encode_utf16().collect();
        let start = range.start.min(units.len());
        let end = range.end.min(units.len());
        *adjusted = Some(start..end);
        units.get(start..end).map(String::from_utf16_lossy)
    }

    fn selected_text_range(
        &mut self,
        _ignore: bool,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<UTF16Selection> {
        let end = utf16_len(&self.preedit);
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..utf16_len(&self.preedit))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<'_, Self>) {
        self.preedit.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.preedit.clear();
        self.blink = None;
        if !text.is_empty() {
            self.emit(TerminalEvent::Text(text.to_owned()));
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        new_text.clone_into(&mut self.preedit);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = self.snapshot.cursor?;
        let frame = Frame {
            left: f32::from(element_bounds.origin.x),
            top: f32::from(element_bounds.origin.y),
            cell_width: self.metrics.cell_width,
            cell_height: self.metrics.cell_height,
        };
        Some(frame.bounds(cursor.row, cursor.column, 1))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<'_, Self>,
    ) -> Option<usize> {
        None
    }
}

impl std::fmt::Debug for TerminalView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TerminalView")
            .field("grid", &self.grid)
            .field("preedit", &self.preedit)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        ClipboardEntry, ClipboardItem, Entity, FileDropEvent, Image, ImageFormat, TestAppContext,
        VisualTestContext, point,
    };
    use ob_terminal::{Key, Link};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_cell_draws_no_ligatures_and_bold_is_semibold() {
        let config = TerminalConfig::default();
        let bold = Style {
            intensity: Intensity::Bold,
            ..Style::PLAIN
        };
        let faces = [Style::PLAIN, bold].map(|style| {
            let font = face(&config, &style);
            (font.weight, font.features.tag_value_list().to_vec())
        });
        let off = vec![("calt".to_owned(), 0)];

        assert_eq!(
            faces,
            [
                (FontWeight::NORMAL, off.clone()),
                (FontWeight::SEMIBOLD, off)
            ]
        );
    }

    type Seen = Rc<RefCell<Vec<TerminalEvent>>>;

    fn window(cx: &mut TestAppContext) -> (Entity<TerminalView>, Seen, &mut VisualTestContext) {
        let seen = Seen::default();
        let sink = Rc::clone(&seen);
        let (view, cx) = cx.add_window_view(move |_window, cx| {
            TerminalView::new(cx, TerminalConfig::default(), move |event| {
                sink.borrow_mut().push(event);
            })
        });
        cx.run_until_parked();
        (view, seen, cx)
    }

    fn scroll_by(cx: &mut VisualTestContext, delta: gpui::ScrollDelta) {
        cx.simulate_event(ScrollEvent {
            position: point(px(40.0), px(30.0)),
            delta,
            ..ScrollEvent::default()
        });
    }

    fn scrolled(seen: &Seen) -> Vec<i32> {
        seen.borrow()
            .iter()
            .filter_map(|event| {
                if let TerminalEvent::Scroll { lines, .. } = event {
                    Some(*lines)
                } else {
                    None
                }
            })
            .collect()
    }

    #[gpui::test]
    fn a_trackpad_moves_a_row_for_each_row_of_pixels(cx: &mut TestAppContext) {
        let (_view, seen, cx) = window(cx);

        for pixels in [8.0, 8.0, 8.0, 8.0, 8.0, -30.0] {
            scroll_by(cx, gpui::ScrollDelta::Pixels(point(px(0.0), px(pixels))));
        }

        assert_eq!(scrolled(&seen), [-1, -1, 1]);
    }

    #[gpui::test]
    fn a_small_wheel_notch_still_moves_a_row(cx: &mut TestAppContext) {
        let (_view, seen, cx) = window(cx);

        scroll_by(cx, gpui::ScrollDelta::Lines(point(0.0, -0.1)));

        assert_eq!(scrolled(&seen), [1]);
    }

    #[gpui::test]
    fn a_click_with_a_modifier_opens_the_link_under_it(cx: &mut TestAppContext) {
        let (view, seen, cx) = window(cx);
        let on_link = point(px(40.0), px(30.0));
        cx.update(|_window, app| {
            view.update(app, |view, cx| {
                let mut snapshot = view.snapshot.clone();
                snapshot.links = vec![Link {
                    row: 1,
                    start_column: 0,
                    end_column: 20,
                    url: "https://example.com/a".into(),
                }];
                view.set_snapshot(snapshot, cx);
            });
        });
        let mut click = |modifiers: gpui::Modifiers| {
            seen.borrow_mut().clear();
            cx.simulate_mouse_down(on_link, MouseButton::Left, modifiers);
            cx.simulate_mouse_up(on_link, MouseButton::Left, modifiers);
            let sent = gestures(&seen).len();
            (cx.opened_url(), sent)
        };

        // a plain click is the program's
        assert_eq!(click(gpui::Modifiers::none()), (None, 2));
        // the program never sees a control click
        assert_eq!(
            click(gpui::Modifiers::control()),
            (Some("https://example.com/a".to_owned()), 0)
        );
    }

    #[gpui::test]
    fn a_shift_click_opens_a_link_and_a_shift_drag_off_it_only_selects(cx: &mut TestAppContext) {
        let (view, seen, cx) = window(cx);
        let on_link = point(px(40.0), px(30.0));
        cx.update(|_window, app| {
            view.update(app, |view, cx| {
                let mut snapshot = view.snapshot.clone();
                snapshot.links = vec![Link {
                    row: 1,
                    start_column: 0,
                    end_column: 20,
                    url: "https://example.com/b".into(),
                }];
                view.set_snapshot(snapshot, cx);
            });
        });
        let shift = gpui::Modifiers::shift();

        cx.simulate_mouse_down(on_link, MouseButton::Left, shift);
        cx.simulate_mouse_move(point(px(40.0), px(90.0)), MouseButton::Left, shift);
        cx.simulate_mouse_up(on_link, MouseButton::Left, shift);
        assert_eq!(cx.opened_url(), None);

        seen.borrow_mut().clear();
        cx.simulate_mouse_down(on_link, MouseButton::Left, shift);
        cx.simulate_mouse_up(on_link, MouseButton::Left, shift);
        assert_eq!(cx.opened_url(), Some("https://example.com/b".to_owned()));
        assert_eq!(
            gestures(&seen),
            [(PointerPhase::Down, true), (PointerPhase::Up, true)]
        );
    }

    #[gpui::test]
    fn a_release_off_the_pane_opens_nothing(cx: &mut TestAppContext) {
        let (view, _seen, cx) = window(cx);
        cx.update(|_window, app| {
            view.update(app, |view, cx| {
                let mut snapshot = view.snapshot.clone();
                snapshot.links = vec![Link {
                    row: 0,
                    start_column: 0,
                    end_column: 20,
                    url: "https://example.com/c".into(),
                }];
                view.set_snapshot(snapshot, cx);
            });
        });
        let shift = gpui::Modifiers::shift();

        cx.simulate_mouse_down(point(px(40.0), px(12.0)), MouseButton::Left, shift);
        cx.simulate_mouse_up(point(px(40.0), px(-20.0)), MouseButton::Left, shift);

        assert_eq!(cx.opened_url(), None);
    }

    /// Each pointer event's phase and whether it carries Shift.
    fn gestures(seen: &Seen) -> Vec<(PointerPhase, bool)> {
        seen.borrow()
            .iter()
            .filter_map(|event| {
                let TerminalEvent::Pointer {
                    phase, modifiers, ..
                } = event
                else {
                    return None;
                };
                Some((*phase, modifiers.contains(Modifiers::SHIFT)))
            })
            .collect()
    }

    #[gpui::test]
    fn a_shift_drag_keeps_shift_and_ends_outside_the_terminal(cx: &mut TestAppContext) {
        let (_view, seen, cx) = window(cx);
        let inside = point(px(40.0), px(30.0));
        let outside = point(px(-20.0), px(-20.0));

        cx.simulate_mouse_down(inside, MouseButton::Left, gpui::Modifiers::shift());
        cx.simulate_mouse_move(
            point(px(90.0), px(30.0)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_down(inside, MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(outside, MouseButton::Left, gpui::Modifiers::none());
        // a release with no press here is someone else's gesture
        cx.simulate_mouse_up(inside, MouseButton::Left, gpui::Modifiers::none());

        assert_eq!(
            gestures(&seen),
            [
                (PointerPhase::Down, true),
                (PointerPhase::Drag, true),
                (PointerPhase::Down, false),
                (PointerPhase::Up, true)
            ]
        );
    }

    #[gpui::test]
    fn control_shift_c_copies_and_v_pastes_the_clipboard(cx: &mut TestAppContext) {
        let (view, seen, cx) = window(cx);
        cx.write_to_clipboard(ClipboardItem::new_string("ls -l".to_owned()));
        cx.update(|window, cx| {
            let focus = view.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        });
        seen.borrow_mut().clear();

        cx.simulate_keystrokes("ctrl-shift-c ctrl-shift-v");
        // shift let go before the key
        cx.simulate_event(KeyUpEvent {
            keystroke: gpui::Keystroke {
                modifiers: gpui::Modifiers::control(),
                key: "v".to_owned(),
                key_char: None,
            },
        });

        assert_eq!(
            *seen.borrow(),
            [
                TerminalEvent::Copy,
                TerminalEvent::Paste("ls -l".to_owned())
            ]
        );
    }

    #[gpui::test]
    fn a_copied_image_is_control_v_and_a_copied_file_is_its_path(cx: &mut TestAppContext) {
        let (view, seen, cx) = window(cx);
        cx.update(|window, cx| {
            let focus = view.read(cx).focus_handle().clone();
            window.focus(&focus, cx);
        });
        let mut pasted = |item: ClipboardItem| {
            seen.borrow_mut().clear();
            cx.write_to_clipboard(item);
            cx.simulate_keystrokes("ctrl-shift-v");
            cx.simulate_event(KeyUpEvent {
                keystroke: gpui::Keystroke {
                    modifiers: gpui::Modifiers::none(),
                    key: "v".to_owned(),
                    key_char: None,
                },
            });
            seen.borrow().clone()
        };
        let image = Image::from_bytes(ImageFormat::Png, vec![1]);
        let file = ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    std::iter::once("/tmp/shot 1.png".into()).collect(),
                )),
                ClipboardEntry::String("shot 1.png".to_owned().into()),
            ],
        };

        assert_eq!(
            [pasted(ClipboardItem::new_image(&image)), pasted(file)],
            [
                vec![TerminalEvent::Key(
                    KeyEvent::press(Key::Char('v')).with(Modifiers::CONTROL)
                )],
                vec![TerminalEvent::Paste("'/tmp/shot 1.png'".to_owned())],
            ]
        );
    }

    #[gpui::test]
    fn dropped_files_paste_their_paths_and_take_the_keyboard(cx: &mut TestAppContext) {
        let (view, seen, cx) = window(cx);
        let position = point(px(40.0), px(30.0));
        let paths = ExternalPaths(
            ["/tmp/a.png".into(), "/tmp/shot 1.png".into()]
                .into_iter()
                .collect(),
        );
        seen.borrow_mut().clear();

        cx.simulate_event(FileDropEvent::Entered { position, paths });
        cx.simulate_event(FileDropEvent::Pending { position });
        cx.simulate_event(FileDropEvent::Submit { position });

        assert_eq!(
            *seen.borrow(),
            [TerminalEvent::Paste(
                "/tmp/a.png '/tmp/shot 1.png'".to_owned()
            )]
        );
        assert!(cx.update(|window, cx| view.read(cx).focus_handle().is_focused(window)));
    }

    #[gpui::test]
    fn the_hint_stays_for_its_time_after_the_latest_copy(cx: &mut TestAppContext) {
        let (view, _seen, cx) = window(cx);
        let shown = |cx: &mut VisualTestContext| view.update(cx, |view, _cx| view.hint.shown());
        let wait = |cx: &mut VisualTestContext, millis| {
            cx.executor().advance_clock(Duration::from_millis(millis));
            cx.run_until_parked();
        };

        view.update(cx, TerminalView::copied);
        wait(cx, 1000);
        view.update(cx, TerminalView::copied);
        wait(cx, 1000);
        assert!(shown(cx));
        wait(cx, 600);
        assert!(!shown(cx));
    }
}
