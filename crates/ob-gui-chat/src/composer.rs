//! The composer: the text the user is writing, as a `ob_gui_api::Pane` with no toolkit.
//!
//! It edits multi-line text, recalls what was sent before, queues a message written while a turn runs and
//! releases it when the turn ends, and says what it wants as an [`Intent`] for the shell to carry out (send, interrupt,
//! cycle the permission mode or the model). The shell owns the lists the cycles walk and the process that
//! answers; the composer sends nothing itself. Sizes are character cells.

use std::collections::VecDeque;

use ob_gui_api::{Key, KeyOutcome, Modifiers, Pane, Size, Token, key_name};
use ob_gui_views::{Span, ViewLine};

use crate::config::ChatSection;

/// What the composer asks of the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Send this message.
    Send(String),
    /// Stop the turn that runs.
    Interrupt,
    /// Move to the next permission mode.
    CycleMode,
    /// Move to the next model.
    CycleModel,
}

/// What to draw: the rows of the text, where the cursor is and how many messages wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerView {
    /// The rows, wrapped to the width, the first behind `> `.
    pub lines: Vec<ViewLine>,
    /// The cursor's row in `lines`.
    pub cursor_row: usize,
    /// The cursor's column in its row, counting the prefix.
    pub cursor_col: usize,
    /// Messages written during a turn that wait for it to end.
    pub queued: usize,
    /// What Tab would complete the `/command` or `@file` under the cursor to, best first.
    pub suggestions: Vec<String>,
}

const PREFIX: usize = 2;

/// The text being written, the history of what was sent and the queue.
#[derive(Debug)]
pub struct Composer {
    chars: Vec<char>,
    cursor: usize,
    width: usize,
    history: Vec<String>,
    history_size: usize,
    suggestion_limit: usize,
    commands: Vec<String>,
    files: Vec<String>,
    recall: Option<usize>,
    draft: Vec<char>,
    busy: bool,
    queue: VecDeque<String>,
    intents: VecDeque<Intent>,
}

fn cells(size: u32) -> usize {
    usize::try_from(size).unwrap_or(usize::MAX)
}

impl Composer {
    /// An empty composer of `size`.
    #[must_use]
    pub fn new(section: &ChatSection, size: Size) -> Self {
        Self {
            chars: Vec::new(),
            cursor: 0,
            width: cells(size.width),
            history: Vec::new(),
            history_size: cells(section.history_size),
            suggestion_limit: cells(section.suggestions),
            commands: Vec::new(),
            files: Vec::new(),
            recall: None,
            draft: Vec::new(),
            busy: false,
            queue: VecDeque::new(),
            intents: VecDeque::new(),
        }
    }

    /// The text so far.
    #[must_use]
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// The oldest thing the composer asked for and the shell has not taken.
    pub fn take_intent(&mut self) -> Option<Intent> {
        self.intents.pop_front()
    }

    /// Tells the composer a turn started or ended. The end of a turn releases the oldest queued message.
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        if !busy && let Some(message) = self.queue.pop_front() {
            self.intents.push_back(Intent::Send(message));
        }
    }

    /// The slash commands and skills the user may type, without the `/`.
    pub fn set_commands(&mut self, commands: Vec<String>) {
        self.commands = commands;
    }

    /// The files an `@` may name, as paths.
    pub fn set_files(&mut self, files: Vec<String>) {
        self.files = files;
    }

    /// Pastes an image the shell holds under `name`: the text gets a `[image: name]` placeholder the shell swaps for
    /// the image when it sends the message.
    pub fn paste_image(&mut self, name: &str) {
        self.paste(&format!("[image: {name}]"));
    }

    /// Inserts pasted text at the cursor: line ends become `\n`, tabs spaces, other control characters go.
    pub fn paste(&mut self, text: &str) {
        let flat = text.replace("\r\n", "\n").replace('\r', "\n");
        let clean: Vec<char> = flat
            .chars()
            .filter_map(|ch| match ch {
                '\t' => Some(' '),
                '\n' => Some('\n'),
                other if other.is_control() => None,
                other => Some(other),
            })
            .collect();
        self.insert(&clean);
    }

    fn insert(&mut self, text: &[char]) {
        self.recall = None;
        let at = self.cursor.min(self.chars.len());
        self.chars.splice(at..at, text.iter().copied());
        self.cursor = at.saturating_add(text.len());
    }

    fn remove(&mut self, from: usize, to: usize) {
        self.recall = None;
        let to = to.min(self.chars.len());
        let from = from.min(to);
        self.chars.drain(from..to);
        self.cursor = from;
    }

    /// Where the line holding `at` starts.
    fn line_start(&self, at: usize) -> usize {
        self.chars
            .get(..at)
            .and_then(|before| before.iter().rposition(|ch| *ch == '\n'))
            .map_or(0, |newline| newline.saturating_add(1))
    }

    /// Where the line holding `at` ends (at its newline, or the end of the text).
    fn line_end(&self, at: usize) -> usize {
        self.chars
            .get(at..)
            .and_then(|after| after.iter().position(|ch| *ch == '\n'))
            .map_or(self.chars.len(), |newline| at.saturating_add(newline))
    }

    /// The `/command` (first word only) or `@file` word the cursor is in: where it starts and its name so far.
    fn token(&self) -> Option<(usize, String)> {
        let before = self.chars.get(..self.cursor)?;
        let start = before
            .iter()
            .rposition(|ch| ch.is_whitespace())
            .map_or(0, |blank| blank.saturating_add(1));
        let word: String = before.get(start..)?.iter().collect();
        let name = match word.chars().next()? {
            '/' if start == 0 => word.strip_prefix('/')?,
            '@' => word.strip_prefix('@')?,
            _other => return None,
        };

        Some((start, name.to_owned()))
    }

    /// What the word under the cursor may complete to, with its sigil: names that start with it, then names that contain it.
    fn suggestions(&self) -> Vec<String> {
        let Some((start, name)) = self.token() else {
            return Vec::new();
        };
        let (sigil, pool) = if start == 0 && self.chars.first() == Some(&'/') {
            ('/', &self.commands)
        } else {
            ('@', &self.files)
        };
        let lower = name.to_lowercase();
        let (head, rest): (Vec<&String>, Vec<&String>) = pool
            .iter()
            .filter(|candidate| candidate.to_lowercase().contains(&lower))
            .partition(|candidate| candidate.to_lowercase().starts_with(&lower));

        head.into_iter()
            .chain(rest)
            .take(self.suggestion_limit)
            .map(|candidate| format!("{sigil}{candidate}"))
            .collect()
    }

    fn complete(&mut self) -> KeyOutcome {
        let (Some((start, _name)), Some(best)) =
            (self.token(), self.suggestions().into_iter().next())
        else {
            return KeyOutcome::Ignored;
        };
        self.remove(start, self.cursor);
        let mut text: Vec<char> = best.chars().collect();
        text.push(' ');
        self.insert(&text);

        KeyOutcome::Consumed
    }

    fn word_start(&self) -> usize {
        let before = self.chars.get(..self.cursor).unwrap_or_default();
        let blanks = before
            .iter()
            .rev()
            .take_while(|ch| ch.is_whitespace())
            .count();
        let word = before
            .iter()
            .rev()
            .skip(blanks)
            .take_while(|ch| !ch.is_whitespace())
            .count();

        self.cursor.saturating_sub(blanks.saturating_add(word))
    }

    fn vertical(&mut self, down: bool) -> bool {
        let start = self.line_start(self.cursor);
        let column = self.cursor.saturating_sub(start);
        let target = if down {
            let end = self.line_end(self.cursor);
            if end >= self.chars.len() {
                return false;
            }
            end.saturating_add(1)
        } else {
            if start == 0 {
                return false;
            }
            self.line_start(start.saturating_sub(1))
        };
        let length = self.line_end(target).saturating_sub(target);
        self.cursor = target.saturating_add(column.min(length));

        true
    }

    fn recall_older(&mut self) {
        let next = match self.recall {
            None if self.history.is_empty() => return,
            None => {
                self.draft = self.chars.clone();
                self.history.len().saturating_sub(1)
            }
            Some(index) => index.saturating_sub(1),
        };
        self.load(next);
    }

    fn recall_newer(&mut self) {
        let Some(index) = self.recall else {
            return;
        };
        if index.saturating_add(1) < self.history.len() {
            self.load(index.saturating_add(1));
        } else {
            self.chars = std::mem::take(&mut self.draft);
            self.cursor = self.chars.len();
            self.recall = None;
        }
    }

    fn load(&mut self, index: usize) {
        self.chars = self
            .history
            .get(index)
            .map_or_default(|text| text.chars().collect());
        self.cursor = self.chars.len();
        self.recall = Some(index);
    }

    fn submit(&mut self) {
        let text = self.text().trim_end().to_owned();
        if text.trim().is_empty() {
            return;
        }
        self.chars.clear();
        self.cursor = 0;
        self.recall = None;
        if self.history.last() != Some(&text) {
            self.history.push(text.clone());
            let extra = self.history.len().saturating_sub(self.history_size);
            self.history.drain(..extra);
        }
        if self.busy || !self.queue.is_empty() {
            self.queue.push_back(text);
        } else {
            self.intents.push_back(Intent::Send(text));
        }
    }

    fn interrupt_or_clear(&mut self) -> KeyOutcome {
        if self.busy {
            self.intents.push_back(Intent::Interrupt);
        } else if self.chars.is_empty() {
            return KeyOutcome::Ignored;
        } else {
            self.chars.clear();
            self.cursor = 0;
            self.recall = None;
            self.draft.clear();
        }

        KeyOutcome::Consumed
    }

    fn delete(&mut self, name: &str) {
        match name {
            "backspace" => self.remove(self.cursor.saturating_sub(1), self.cursor),
            "delete" => self.remove(self.cursor, self.cursor.saturating_add(1)),
            "ctrl-w" => self.remove(self.word_start(), self.cursor),
            _line => self.remove(self.line_start(self.cursor), self.cursor),
        }
    }

    fn travel(&mut self, name: &str) {
        match name {
            "left" => self.cursor = self.cursor.saturating_sub(1),
            "right" => self.cursor = self.cursor.saturating_add(1).min(self.chars.len()),
            "home" | "ctrl-a" => self.cursor = self.line_start(self.cursor),
            "end" | "ctrl-e" => self.cursor = self.line_end(self.cursor),
            "up" if !self.vertical(false) => self.recall_older(),
            "down" if !self.vertical(true) => self.recall_newer(),
            _moved => {}
        }
    }

    fn edit(&mut self, name: &str, modifiers: Modifiers) -> KeyOutcome {
        let alt = modifiers.contains(Modifiers::ALT);
        match name {
            "enter" if alt || modifiers.contains(Modifiers::SHIFT) => self.insert(&['\n']),
            "enter" => self.submit(),
            "backspace" | "delete" | "ctrl-w" | "ctrl-u" => self.delete(name),
            "left" | "right" | "home" | "ctrl-a" | "end" | "ctrl-e" | "up" | "down" => {
                self.travel(name);
            }
            "tab" => return self.complete(),
            "shift-tab" => self.intents.push_back(Intent::CycleMode),
            "m" if alt => self.intents.push_back(Intent::CycleModel),
            "escape" | "ctrl-c" => return self.interrupt_or_clear(),
            "space" | " " => self.insert(&[' ']),
            other => {
                let mut typed = other.chars();
                let (Some(ch), None) = (typed.next(), typed.next()) else {
                    return KeyOutcome::Ignored;
                };
                if alt
                    || modifiers.contains(Modifiers::CTRL)
                    || modifiers.contains(Modifiers::SUPER)
                {
                    return KeyOutcome::Ignored;
                }
                self.insert(&[ch]);
            }
        }

        KeyOutcome::Consumed
    }

    /// The rows of one logical line wrapped to `columns`, with one more row when the cursor can sit past a full one.
    fn rows_of(line: &[char], columns: usize) -> Vec<String> {
        let rows = line
            .len()
            .checked_div(columns)
            .unwrap_or(0)
            .saturating_add(1);

        (0..rows)
            .map(|row| {
                let from = row.saturating_mul(columns).min(line.len());
                let to = from.saturating_add(columns).min(line.len());
                line.get(from..to).unwrap_or_default().iter().collect()
            })
            .collect()
    }
}

impl Pane<ComposerView> for Composer {
    fn title(&self) -> String {
        "compose".to_owned()
    }

    fn resized(&mut self, size: Size) {
        self.width = cells(size.width);
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        self.edit(&name, key.modifiers)
    }

    fn view(&mut self) -> ComposerView {
        let columns = self.width.saturating_sub(PREFIX).max(1);
        let cursor_line = self.line_start(self.cursor);
        let mut lines: Vec<ViewLine> = Vec::new();
        let mut cursor = (0, PREFIX);
        let mut start = 0_usize;
        for line in self.chars.split(|ch| *ch == '\n') {
            if start == cursor_line {
                cursor = cursor_cell(self.cursor.saturating_sub(start), columns, lines.len());
            }
            for row in Self::rows_of(line, columns) {
                lines.push(row_line(lines.is_empty(), row));
            }
            start = start.saturating_add(line.len()).saturating_add(1);
        }

        ComposerView {
            lines,
            cursor_row: cursor.0,
            cursor_col: cursor.1,
            queued: self.queue.len(),
            suggestions: self.suggestions(),
        }
    }
}

/// The row and column of the cursor `offset` characters into a line whose first row is row `first`.
fn cursor_cell(offset: usize, columns: usize, first: usize) -> (usize, usize) {
    (
        first.saturating_add(offset.checked_div(columns).unwrap_or(0)),
        PREFIX.saturating_add(offset.checked_rem(columns).unwrap_or(0)),
    )
}

fn row_line(first: bool, row: String) -> ViewLine {
    let (prefix, token) = if first {
        ("> ", Token::Accent)
    } else {
        ("  ", Token::MutedForeground)
    };

    ViewLine {
        spans: vec![Span::new(prefix, token), Span::new(row, Token::Foreground)],
        selected: false,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn composer(width: u32) -> Composer {
        Composer::new(&ChatSection::default(), Size { width, height: 10 })
    }

    fn tap(composer: &mut Composer, names: &[&str]) {
        for name in names {
            let (base, modifiers) = match *name {
                "S-enter" => ("enter", Modifiers::SHIFT),
                "S-tab" => ("tab", Modifiers::SHIFT),
                "A-m" => ("m", Modifiers::ALT),
                "C-w" => ("w", Modifiers::CTRL),
                "C-u" => ("u", Modifiers::CTRL),
                plain => (plain, Modifiers::NONE),
            };
            composer.key(&Key {
                name: base.to_owned(),
                modifiers,
            });
        }
    }

    fn typed(composer: &mut Composer, text: &str) {
        for ch in text.chars() {
            tap(composer, &[ch.to_string().as_str()]);
        }
    }

    fn rows(composer: &mut Composer) -> Vec<String> {
        composer.view().lines.iter().map(ViewLine::text).collect()
    }

    #[test]
    fn editing_moves_inserts_and_deletes_at_the_cursor() {
        let mut compose = composer(40);
        typed(&mut compose, "hello world");
        tap(&mut compose, &["C-w"]);
        assert_eq!(compose.text(), "hello ");
        typed(&mut compose, "x");
        tap(&mut compose, &["left", "left", "backspace", "delete"]);
        assert_eq!(compose.text(), "hellx");
        tap(&mut compose, &["S-enter", "home"]);
        typed(&mut compose, "ab");
        assert_eq!(compose.text(), "hell\nabx");
        tap(&mut compose, &["up", "end", "C-u"]);
        assert_eq!(compose.text(), "\nabx");
    }

    #[test]
    fn enter_sends_once_ignores_blank_text_and_a_busy_turn_queues_until_it_ends() {
        let mut compose = composer(40);
        tap(&mut compose, &["enter"]);
        typed(&mut compose, "one");
        tap(&mut compose, &["enter"]);
        compose.set_busy(true);
        typed(&mut compose, "two");
        tap(&mut compose, &["enter", "escape"]);

        assert_eq!(compose.take_intent(), Some(Intent::Send("one".to_owned())));
        assert_eq!(compose.take_intent(), Some(Intent::Interrupt));
        assert_eq!(compose.take_intent(), None);
        assert_eq!(compose.view().queued, 1);
        compose.set_busy(false);
        assert_eq!(compose.take_intent(), Some(Intent::Send("two".to_owned())));
        assert_eq!(compose.view().queued, 0);
    }

    #[test]
    fn clearing_a_recalled_message_forgets_the_recall() {
        let mut compose = composer(40);
        for text in ["one", "two"] {
            typed(&mut compose, text);
            tap(&mut compose, &["enter"]);
        }
        tap(&mut compose, &["up", "up", "escape", "down"]);

        assert_eq!(compose.text(), "");
    }

    #[test]
    fn a_message_written_after_a_release_waits_behind_the_queue() {
        let mut compose = composer(40);
        compose.set_busy(true);
        for text in ["two", "three"] {
            typed(&mut compose, text);
            tap(&mut compose, &["enter"]);
        }
        compose.set_busy(false);
        assert_eq!(compose.take_intent(), Some(Intent::Send("two".to_owned())));
        typed(&mut compose, "four");
        tap(&mut compose, &["enter"]);
        assert_eq!(compose.take_intent(), None);

        let mut released = Vec::new();
        for _turn in 0..2 {
            compose.set_busy(true);
            compose.set_busy(false);
            released.extend(compose.take_intent());
        }
        assert_eq!(
            released,
            [
                Intent::Send("three".to_owned()),
                Intent::Send("four".to_owned())
            ]
        );
    }

    #[test]
    fn up_and_down_recall_what_was_sent_and_come_back_to_the_draft() {
        let mut compose = composer(40);
        for text in ["one", "two"] {
            typed(&mut compose, text);
            tap(&mut compose, &["enter"]);
        }
        typed(&mut compose, "dr");
        let seen: Vec<String> = ["up", "up", "up", "down", "down", "down"]
            .iter()
            .map(|name| {
                tap(&mut compose, &[name]);
                compose.text()
            })
            .collect();

        assert_eq!(seen, ["two", "one", "one", "two", "dr", "dr"]);
    }

    #[test]
    fn the_view_wraps_and_puts_the_cursor_after_the_text() {
        let mut compose = composer(6);
        compose.paste("abcdef\r\ng\u{7}h\ti");
        assert_eq!(compose.text(), "abcdef\ngh i");
        assert_eq!(
            rows(&mut compose),
            ["> abcd", "  ef", "  gh i", "  "].map(str::to_owned)
        );
        let view = compose.view();
        assert_eq!((view.cursor_row, view.cursor_col), (3, 2));

        tap(&mut compose, &["up", "up"]);
        let view = compose.view();
        assert_eq!((view.cursor_row, view.cursor_col), (1, 2));
    }

    #[test]
    fn tab_completes_a_command_at_the_start_or_a_file_after_an_at_and_nothing_else() {
        let mut compose = composer(40);
        compose.set_commands(vec!["help".to_owned(), "model".to_owned()]);
        compose.set_files(
            ["src/lib.rs", "docs/src.md", "README"]
                .map(str::to_owned)
                .to_vec(),
        );

        typed(&mut compose, "/m");
        assert_eq!(compose.view().suggestions, ["/model"]);
        tap(&mut compose, &["tab"]);
        assert_eq!(compose.text(), "/model ");

        typed(&mut compose, "see @sr");
        assert_eq!(compose.view().suggestions, ["@src/lib.rs", "@docs/src.md"]);
        tap(&mut compose, &["tab"]);
        assert_eq!(compose.text(), "/model see @src/lib.rs ");

        typed(&mut compose, "/he");
        assert_eq!(compose.view().suggestions, Vec::<String>::new());
    }

    #[test]
    fn a_pasted_image_leaves_a_placeholder() {
        let mut compose = composer(40);
        typed(&mut compose, "look: ");
        compose.paste_image("shot.png");

        assert_eq!(compose.text(), "look: [image: shot.png]");
    }

    #[test]
    fn shift_tab_and_alt_m_ask_for_the_next_mode_and_model() {
        let mut compose = composer(40);
        tap(&mut compose, &["S-tab", "A-m"]);

        assert_eq!(compose.take_intent(), Some(Intent::CycleMode));
        assert_eq!(compose.take_intent(), Some(Intent::CycleModel));
    }
}
