//! The chat pane: the transcript as a scrolling, selectable list of lines, built for `ob_gui_api::Pane`.
//!
//! State and logic live here with no toolkit; the shell draws the [`ViewLine`]s. Blocks render once per change
//! and are cached, only the lines in the viewport are handed out, and the view follows the tail until the user
//! scrolls up. Sizes are character cells: the width wraps text, the height is the rows shown.

use ob_gui_api::{Key, KeyOutcome, Pane, Size, key_name};
use ob_gui_views::ViewLine;

use crate::config::ChatSection;
use crate::event::ChatEvent;
use crate::render::{Options, block_lines};
use crate::transcript::Transcript;

/// One block's rendered lines and what they were rendered from.
#[derive(Debug, Default)]
struct Cached {
    revision: Option<u64>,
    width: usize,
    lines: Vec<ViewLine>,
}

/// A run of lines the user marks to copy: both ends are line numbers of the whole transcript.
#[derive(Debug, Clone, Copy)]
struct Selection {
    anchor: usize,
    cursor: usize,
}

impl Selection {
    fn covers(self, line: usize) -> bool {
        (self.anchor.min(self.cursor)..=self.anchor.max(self.cursor)).contains(&line)
    }
}

/// The chat of one workspace.
#[derive(Debug)]
pub struct ChatPane {
    transcript: Transcript,
    options: Options,
    height: usize,
    cache: Vec<Cached>,
    offset: usize,
    follow: bool,
    selection: Option<Selection>,
    copy: Option<String>,
}

fn cells(size: u32) -> usize {
    usize::try_from(size).unwrap_or(usize::MAX)
}

impl ChatPane {
    /// An empty chat of `size`, following its tail.
    #[must_use]
    pub fn new(section: &ChatSection, size: Size) -> Self {
        Self {
            transcript: Transcript::new(),
            options: Options {
                width: cells(size.width),
                tool_output_lines: cells(section.tool_output_lines),
            },
            height: cells(size.height),
            cache: Vec::new(),
            offset: 0,
            follow: true,
            selection: None,
            copy: None,
        }
    }

    /// Adds what happened. Returns whether the chat changed, so the shell redraws.
    pub fn push(&mut self, event: ChatEvent) -> bool {
        self.transcript.apply(event).is_some()
    }

    /// The text the user asked to copy since the last call, once; the shell puts it on the clipboard.
    pub const fn take_copy(&mut self) -> Option<String> {
        self.copy.take()
    }

    /// Marks lines `from` to `to` (counted from the first line of the transcript, either way round), as a pointer
    /// drag does.
    pub const fn select(&mut self, from: usize, to: usize) {
        self.selection = Some(Selection {
            anchor: from,
            cursor: to,
        });
    }

    /// Scrolls by `delta` lines (negative is up). Scrolling to the end follows the tail again.
    pub fn scroll(&mut self, delta: isize) {
        self.settle();
        let last = self.max_offset();
        self.offset = self.offset.min(last).saturating_add_signed(delta).min(last);
        self.follow = self.offset == last;
    }

    /// While following the tail, the offset is the end of the text as it is now, not as the last draw left it.
    fn settle(&mut self) {
        self.sync();
        if self.follow {
            self.offset = self.max_offset();
        }
    }

    fn sync(&mut self) {
        let width = self.options.width;
        self.cache
            .resize_with(self.transcript.blocks().len(), Cached::default);
        for (index, (block, entry)) in self
            .transcript
            .blocks()
            .iter()
            .zip(self.cache.iter_mut())
            .enumerate()
        {
            let revision = self.transcript.revision(index);
            if entry.revision != revision || entry.width != width {
                entry.lines = block_lines(block, &self.options);
                entry.revision = revision;
                entry.width = width;
            }
        }
    }

    /// Lines in all, with one blank between blocks.
    fn total(&self) -> usize {
        let lines: usize = self.cache.iter().map(|entry| entry.lines.len()).sum();

        lines.saturating_add(self.cache.len().saturating_sub(1))
    }

    fn max_offset(&self) -> usize {
        self.total().saturating_sub(self.height)
    }

    /// Up to `count` lines from line `start`, walking blocks and no lines before it.
    fn window(&self, start: usize, count: usize) -> Vec<ViewLine> {
        let last = self.cache.len().saturating_sub(1);
        let mut out: Vec<ViewLine> = Vec::new();
        let mut position = 0_usize;
        for (index, entry) in self.cache.iter().enumerate() {
            let span = entry.lines.len().saturating_add(usize::from(index < last));
            let next = position.saturating_add(span);
            if next > start && out.len() < count {
                let skip = start.saturating_sub(position);
                let room = count.saturating_sub(out.len());
                out.extend(
                    entry
                        .lines
                        .iter()
                        .cloned()
                        .chain((index < last).then(ViewLine::default))
                        .skip(skip)
                        .take(room),
                );
            }
            position = next;
        }

        out
    }

    fn move_cursor(&mut self, delta: isize) {
        let end = self.total().saturating_sub(1);
        let Some(selection) = self.selection.as_mut() else {
            return;
        };
        selection.cursor = selection.cursor.saturating_add_signed(delta).min(end);
        let cursor = selection.cursor;
        if cursor < self.offset {
            self.offset = cursor;
            self.follow = false;
        } else if cursor >= self.offset.saturating_add(self.height) {
            self.offset = cursor.saturating_add(1).saturating_sub(self.height);
            self.follow = self.offset >= self.max_offset();
        }
    }

    fn copy_selection(&mut self) {
        let Some(selection) = self.selection.take() else {
            return;
        };
        let first = selection.anchor.min(selection.cursor);
        let count = selection
            .anchor
            .max(selection.cursor)
            .saturating_sub(first)
            .saturating_add(1);
        let text: Vec<String> = self
            .window(first, count)
            .iter()
            .map(|line| line.text().trim_end().to_owned())
            .collect();
        self.copy = Some(text.join("\n"));
    }

    fn step(&mut self, delta: isize) {
        if self.selection.is_some() {
            self.move_cursor(delta);
        } else {
            self.scroll(delta);
        }
    }

    fn half_page(&self) -> isize {
        isize::try_from(self.height / 2)
            .unwrap_or(isize::MAX)
            .max(1)
    }
}

impl Pane<Vec<ViewLine>> for ChatPane {
    fn title(&self) -> String {
        "chat".to_owned()
    }

    fn resized(&mut self, size: Size) {
        self.options.width = cells(size.width);
        self.height = cells(size.height);
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        self.settle();
        match key_name(key).as_str() {
            "down" | "j" => self.step(1),
            "up" | "k" => self.step(-1),
            "ctrl-d" | "pagedown" => self.step(self.half_page()),
            "ctrl-u" | "pageup" => self.step(self.half_page().saturating_neg()),
            "g" | "home" => self.scroll(isize::MIN),
            "G" | "end" => self.scroll(isize::MAX),
            "v" if self.selection.is_none() => self.select(self.offset, self.offset),
            "y" if self.selection.is_some() => self.copy_selection(),
            "escape" if self.selection.is_some() => self.selection = None,
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.sync();
        let last = self.max_offset();
        self.offset = if self.follow {
            last
        } else {
            self.offset.min(last)
        };
        let mut lines = self.window(self.offset, self.height);
        if let Some(selection) = self.selection {
            for (index, line) in lines.iter_mut().enumerate() {
                line.selected = selection.covers(self.offset.saturating_add(index));
            }
        }

        lines
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use super::*;

    fn pane(width: u32, height: u32) -> ChatPane {
        ChatPane::new(&ChatSection::default(), Size { width, height })
    }

    fn say(pane: &mut ChatPane, texts: &[&str]) {
        for text in texts {
            assert!(pane.push(ChatEvent::User {
                text: (*text).to_owned()
            }));
        }
    }

    fn press(pane: &mut ChatPane, names: &[&str]) {
        for name in names {
            let key = match *name {
                "G" => Key {
                    name: "g".to_owned(),
                    modifiers: Modifiers::SHIFT,
                },
                "ctrl-d" => Key {
                    name: "d".to_owned(),
                    modifiers: Modifiers::CTRL,
                },
                plain => Key {
                    name: plain.to_owned(),
                    modifiers: Modifiers::NONE,
                },
            };
            assert_eq!(pane.key(&key), KeyOutcome::Consumed, "key {name}");
        }
    }

    fn texts(pane: &mut ChatPane) -> Vec<String> {
        pane.view().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn the_view_follows_the_tail_until_the_user_scrolls_up_and_again_at_the_end() {
        let mut pane = pane(40, 3);
        say(&mut pane, &["m0", "m1", "m2"]);
        assert_eq!(texts(&mut pane), ["> m1", "", "> m2"]);

        press(&mut pane, &["k"]);
        assert_eq!(texts(&mut pane), ["", "> m1", ""]);
        say(&mut pane, &["m3"]);
        assert_eq!(texts(&mut pane), ["", "> m1", ""]);

        press(&mut pane, &["G"]);
        assert_eq!(texts(&mut pane), ["> m2", "", "> m3"]);
        say(&mut pane, &["m4"]);
        assert_eq!(texts(&mut pane), ["> m3", "", "> m4"]);
    }

    #[test]
    fn a_key_after_new_text_scrolls_from_the_tail_not_from_the_last_draw() {
        let mut pane = pane(40, 3);
        say(&mut pane, &["m0", "m1", "m2"]);
        texts(&mut pane);
        say(&mut pane, &["m3", "m4"]);

        press(&mut pane, &["k"]);
        assert_eq!(texts(&mut pane), ["", "> m3", ""]);
    }

    #[test]
    fn only_the_lines_in_the_viewport_are_handed_out() {
        let mut pane = pane(40, 4);
        let texts_in: Vec<String> = (0..1000).map(|number| format!("m{number}")).collect();
        let refs: Vec<&str> = texts_in.iter().map(String::as_str).collect();
        say(&mut pane, &refs);

        assert_eq!(texts(&mut pane), ["", "> m998", "", "> m999"]);
    }

    #[test]
    fn a_selection_marks_lines_and_yank_hands_their_text_over_once() {
        let mut pane = pane(40, 5);
        say(&mut pane, &["m0", "m1", "m2"]);

        press(&mut pane, &["v", "j", "j"]);
        let marks: Vec<bool> = pane.view().iter().map(|line| line.selected).collect();
        assert_eq!(marks, [true, true, true, false, false]);

        press(&mut pane, &["y"]);
        assert_eq!(pane.take_copy(), Some("> m0\n\n> m1".to_owned()));
        assert_eq!(pane.take_copy(), None);
        assert!(pane.view().iter().all(|line| !line.selected));
    }

    #[test]
    fn a_resize_wraps_the_text_again() {
        let mut pane = pane(40, 10);
        say(&mut pane, &["aaa bbb"]);
        assert_eq!(texts(&mut pane), ["> aaa bbb"]);

        pane.resized(Size {
            width: 5,
            height: 10,
        });
        assert_eq!(texts(&mut pane), ["> aaa", "  bbb"]);
    }
}
