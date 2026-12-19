//! A multi-line composer on GPUI's input-handler API (`EntityInputHandler`, which is what an IME talks to).
//! Adapted from the gpui `input` example, which is single-line: here each logical line is shaped on its own, since
//! `shape_line` rejects a newline. No soft wrap; see the gaps list in the decision record.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, GlobalElementId, LayoutId, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, rgb, rgba, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    composer,
    [Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectAll, Home, End, Enter, Paste, Cut, Copy]
);

const VISIBLE_LINES: usize = 8;

pub struct Composer {
    focus_handle: FocusHandle,
    pub content: SharedString,
    pub selected_range: Range<usize>,
    selection_reversed: bool,
    pub marked_range: Option<Range<usize>>,
    layouts: Vec<ShapedLine>,
    line_ranges: Vec<Range<usize>>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    first_line: usize,
}

fn line_ranges(content: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (index, character) in content.char_indices() {
        if character == '\n' {
            ranges.push(start..index);
            start = index + 1;
        }
    }
    ranges.push(start..content.len());
    ranges
}

impl Composer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            layouts: Vec::new(),
            line_ranges: vec![0..0],
            last_bounds: None,
            is_selecting: false,
            first_line: 0,
        }
    }

    fn cursor(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(index, _)| (index < offset).then_some(index)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(index, _)| (index > offset).then_some(index)).unwrap_or(self.content.len())
    }

    fn line_of(&self, offset: usize) -> usize {
        self.line_ranges.iter().position(|range| offset <= range.end).unwrap_or(self.line_ranges.len() - 1)
    }

    fn vertical(&self, direction: isize) -> usize {
        let offset = self.cursor();
        let line = self.line_of(offset);
        let target = line as isize + direction;
        if target < 0 {
            return 0;
        }
        let Some(range) = self.line_ranges.get(target as usize) else {
            return self.content.len();
        };
        let cursor_x = self.layouts.get(line).map_or(px(0.), |layout| layout.x_for_index(offset - self.line_ranges[line].start));
        let column = self.layouts.get(target as usize).map_or(0, |layout| layout.closest_index_for_x(cursor_x));
        range.start + column.min(range.end - range.start)
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selected_range.is_empty() { self.previous_boundary(self.cursor()) } else { self.selected_range.start };
        self.move_to(target, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selected_range.is_empty() { self.next_boundary(self.selected_range.end) } else { self.selected_range.end };
        self.move_to(target, window, cx);
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(-1), window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(1), window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.line_of(self.cursor());
        self.move_to(self.line_ranges[line].start, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.line_of(self.cursor());
        self.move_to(self.line_ranges[line].end, window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    pub fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), true) = (self.last_bounds, !self.layouts.is_empty()) else {
            return 0;
        };
        let line_height = bounds.size.height / VISIBLE_LINES.min(self.layouts.len()) as f32;
        let row = ((position.y - bounds.top()) / line_height).floor().max(0.0) as usize;
        let line = (self.first_line + row).min(self.layouts.len() - 1);
        let range = &self.line_ranges[line];
        range.start + self.layouts[line].closest_index_for_x(position.x - bounds.left()).min(range.end - range.start)
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for character in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += character.len_utf16();
            utf8 += character.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for character in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += character.len_utf8();
            utf16 += character.len_utf16();
        }
        utf16
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn splice(&mut self, range: Range<usize>, text: &str) {
        self.content = format!("{}{}{}", &self.content[..range.start], text, &self.content[range.end..]).into();
        self.line_ranges = line_ranges(&self.content);
    }
}

impl EntityInputHandler for Composer {
    fn text_for_range(&mut self, range_utf16: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|range| self.range_from_utf16(range)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        self.splice(range.clone(), text);
        self.selected_range = range.start + text.len()..range.start + text.len();
        self.selection_reversed = false;
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range_utf16: Option<Range<usize>>, text: &str, selected_utf16: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|range| self.range_from_utf16(range)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        self.splice(range.clone(), text);
        self.marked_range = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start_utf16 = self.offset_to_utf16(range.start);
        let inserted_utf16 = text.encode_utf16().count();
        self.selected_range = selected_utf16
            .map(|selected| self.range_from_utf16(&(start_utf16 + selected.start.min(inserted_utf16)..start_utf16 + selected.end.min(inserted_utf16))))
            .unwrap_or_else(|| range.start + text.len()..range.start + text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range_utf16: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let line = self.line_of(range.start);
        let row = line.checked_sub(self.first_line).filter(|row| *row < VISIBLE_LINES)?;
        let layout = self.layouts.get(line)?;
        let line_height = bounds.size.height / VISIBLE_LINES.min(self.layouts.len()) as f32;
        let line_start = self.line_ranges[line].start;
        let top = bounds.top() + line_height * row as f32;
        Some(Bounds::from_corners(
            point(bounds.left() + layout.x_for_index(range.start - line_start), top),
            point(bounds.left() + layout.x_for_index(range.end.saturating_sub(line_start).min(layout.len())), top + line_height),
        ))
    }

    fn character_index_for_point(&mut self, position: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        self.last_bounds?.localize(&position)?;
        Some(self.offset_to_utf16(self.index_for_position(position)))
    }
}

struct ComposerElement {
    input: Entity<Composer>,
}

struct Prepaint {
    lines: Vec<ShapedLine>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    first_line: usize,
}

impl Element for ComposerElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let lines = self.input.read(cx).line_ranges.len().clamp(1, VISIBLE_LINES);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Prepaint {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let marked = input.marked_range.clone();
        let mut lines = Vec::new();
        let mut selections = Vec::new();
        let mut cursor = None;
        let cursor_offset = input.cursor();
        let cursor_line = input.line_of(cursor_offset);
        let first_line = if cursor_line < input.first_line {
            cursor_line
        } else if cursor_line >= input.first_line + VISIBLE_LINES {
            cursor_line + 1 - VISIBLE_LINES
        } else {
            input.first_line
        };
        for (index, range) in input.line_ranges.iter().enumerate() {
            let text: SharedString = content[range.clone()].to_string().into();
            let base = TextRun { len: text.len(), font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
            let marked_here = marked.as_ref().and_then(|mark| {
                let start = mark.start.max(range.start);
                let end = mark.end.min(range.end);
                (start < end).then(|| start - range.start..end - range.start)
            });
            let runs: Vec<TextRun> = match marked_here {
                Some(mark) => vec![
                    TextRun { len: mark.start, ..base.clone() },
                    TextRun { len: mark.end - mark.start, underline: Some(UnderlineStyle { color: Some(base.color), thickness: px(1.0), wavy: false }), ..base.clone() },
                    TextRun { len: text.len() - mark.end, ..base },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect(),
                None => vec![base],
            };
            let shaped = window.text_system().shape_line(text, font_size, &runs, None);
            let visible = index >= first_line && index < first_line + VISIBLE_LINES;
            let top = bounds.top() + line_height * index.saturating_sub(first_line) as f32;
            let selected = input.selected_range.clone();
            if visible && !selected.is_empty() && selected.start <= range.end && selected.end >= range.start {
                let from = selected.start.max(range.start) - range.start;
                let to = selected.end.min(range.end) - range.start;
                selections.push(fill(Bounds::from_corners(point(bounds.left() + shaped.x_for_index(from), top), point(bounds.left() + shaped.x_for_index(to), top + line_height)), rgba(0x3311ff30)));
            }
            if visible && selected.is_empty() && cursor_offset >= range.start && cursor_offset <= range.end {
                cursor = Some(fill(Bounds::new(point(bounds.left() + shaped.x_for_index(cursor_offset - range.start), top), size(px(2.), line_height)), rgb(0x3366ff)));
            }
            lines.push(shaped);
        }
        Prepaint { lines, cursor, selections, first_line }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), prepaint: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection);
        }
        let line_height = window.line_height();
        for (row, line) in prepaint.lines.iter().skip(prepaint.first_line).take(VISIBLE_LINES).enumerate() {
            let origin = point(bounds.left(), bounds.top() + line_height * row as f32);
            line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx).ok();
        }
        if focus_handle.is_focused(window) && let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
        let lines = std::mem::take(&mut prepaint.lines);
        let first_line = prepaint.first_line;
        self.input.update(cx, |input, _| {
            input.layouts = lines;
            input.last_bounds = Some(bounds);
            input.first_line = first_line;
        });
    }
}

impl Focusable for Composer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Composer")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                this.is_selecting = true;
                let offset = this.index_for_position(event.position);
                if event.modifiers.shift { this.select_to(offset, window, cx) } else { this.move_to(offset, window, cx) }
            }))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.is_selecting = false))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                if this.is_selecting {
                    let offset = this.index_for_position(event.position);
                    this.select_to(offset, window, cx);
                }
            }))
            .bg(rgb(0x2b2d30))
            .border_t_1()
            .border_color(rgb(0x4e5157))
            .p(px(8.))
            .child(ComposerElement { input: cx.entity() })
    }
}

pub fn bind_keys(cx: &mut App) {
    use gpui::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, None),
        KeyBinding::new("delete", Delete, None),
        KeyBinding::new("left", Left, None),
        KeyBinding::new("right", Right, None),
        KeyBinding::new("up", Up, None),
        KeyBinding::new("down", Down, None),
        KeyBinding::new("shift-left", SelectLeft, None),
        KeyBinding::new("shift-right", SelectRight, None),
        KeyBinding::new("ctrl-a", SelectAll, None),
        KeyBinding::new("home", Home, None),
        KeyBinding::new("end", End, None),
        KeyBinding::new("enter", Enter, None),
        KeyBinding::new("ctrl-v", Paste, None),
        KeyBinding::new("ctrl-x", Cut, None),
        KeyBinding::new("ctrl-c", Copy, None),
    ]);
}
