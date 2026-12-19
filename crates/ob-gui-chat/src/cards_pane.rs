//! The cards pane: a conversation's tool calls as a cursor-driven list, built for `ob_gui_api::Pane`.

use std::collections::BTreeSet;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_gui_views::ViewLine;

use crate::cards::{Card, ToolCall, card, header_line, hunk_body_lines, hunk_header_line};

/// One hunk of an edit, which the shell shows in the diff pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkTarget {
    /// The call that made the edit.
    pub call_id: String,
    /// Absolute path of the edited file.
    pub path: String,
    /// Which hunk of the call's patch.
    pub hunk: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Card(usize),
    Hunk(usize, usize),
}

/// The tool calls of one conversation.
#[derive(Debug, Default)]
pub struct CardsPane {
    cards: Vec<Card>,
    open: BTreeSet<String>,
    cursor: usize,
    wanted: Option<HunkTarget>,
}

impl CardsPane {
    /// An empty pane.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the cards with those of `calls`; `root` is the workspace folder. Returns whether anything to draw changed.
    pub fn update(&mut self, calls: &[ToolCall], root: &str) -> bool {
        let cards: Vec<Card> = calls.iter().map(|call| card(call, root)).collect();
        if cards == self.cards {
            return false;
        }
        self.cards = cards;
        self.cursor = self.cursor.min(self.rows().len().saturating_sub(1));

        true
    }

    /// The hunk the user asked to see since the last call, once.
    pub const fn take_target(&mut self) -> Option<HunkTarget> {
        self.wanted.take()
    }

    fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        for (index, each) in self.cards.iter().enumerate() {
            out.push(Row::Card(index));
            if !self.open.contains(&each.id) {
                continue;
            }
            let hunks = each.edit.as_ref().map_or(0, |edit| edit.hunks.len());
            out.extend((0..hunks).map(|hunk| Row::Hunk(index, hunk)));
        }

        out
    }

    fn move_cursor(&mut self, delta: isize) {
        let last = self.rows().len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    /// The card under the cursor, whichever of its rows it is on.
    fn current(&self) -> Option<(usize, &Card)> {
        let index = match self.rows().get(self.cursor)? {
            Row::Card(index) | Row::Hunk(index, _) => *index,
        };

        Some((index, self.cards.get(index)?))
    }

    fn set_open(&mut self, want_open: bool) {
        let Some((index, current)) = self.current() else {
            return;
        };
        if current.edit.is_none() {
            return;
        }
        let id = current.id.clone();
        if want_open {
            self.open.insert(id);
            return;
        }
        self.open.remove(&id);
        self.cursor = self
            .rows()
            .iter()
            .position(|row| *row == Row::Card(index))
            .unwrap_or_default();
    }

    fn enter(&mut self) {
        match self.rows().get(self.cursor).copied() {
            Some(Row::Card(index)) => {
                let open = self
                    .cards
                    .get(index)
                    .is_some_and(|each| self.open.contains(&each.id));
                self.set_open(!open);
            }
            Some(Row::Hunk(index, hunk)) => {
                self.wanted = self.cards.get(index).and_then(|each| {
                    Some(HunkTarget {
                        call_id: each.id.clone(),
                        path: each.edit.as_ref()?.path.clone(),
                        hunk,
                    })
                });
            }
            None => {}
        }
    }

    /// The lines of the list, with the cursor on one.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        if self.cards.is_empty() {
            return vec![ViewLine::plain("no tool calls yet", Token::MutedForeground)];
        }
        let mut out = Vec::new();
        for (position, row) in self.rows().iter().enumerate() {
            let Some(mut line) = self.row_line(*row) else {
                continue;
            };
            line.selected = position == self.cursor;
            out.push(line);
            if let Row::Hunk(index, hunk) = *row {
                out.extend(self.body(index, hunk));
            }
        }

        out
    }

    fn row_line(&self, row: Row) -> Option<ViewLine> {
        match row {
            Row::Card(index) => {
                let each = self.cards.get(index)?;
                Some(header_line(each, self.open.contains(&each.id)))
            }
            Row::Hunk(index, hunk) => {
                let edit = self.cards.get(index)?.edit.as_ref()?;
                Some(hunk_header_line(edit.hunks.get(hunk)?))
            }
        }
    }

    fn body(&self, index: usize, hunk: usize) -> Vec<ViewLine> {
        self.cards
            .get(index)
            .and_then(|each| each.edit.as_ref())
            .and_then(|edit| edit.hunks.get(hunk))
            .map_or_else(Vec::new, hunk_body_lines)
    }
}

impl Pane<Vec<ViewLine>> for CardsPane {
    fn title(&self) -> String {
        "tool calls".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        match key_name(key).as_str() {
            "down" | "j" => self.move_cursor(1),
            "up" | "k" => self.move_cursor(-1),
            "right" | "l" => self.set_open(true),
            "left" | "h" => self.set_open(false),
            "enter" => self.enter(),
            _other => return KeyOutcome::Ignored,
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn edit(id: &str, path: &str) -> ToolCall {
        ToolCall {
            id: id.to_owned(),
            name: "Edit".to_owned(),
            input: json!({ "file_path": path }),
            response: Some(json!({ "filePath": path, "structuredPatch": [
                { "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-a", "+b"] },
                { "oldStart": 9, "oldLines": 1, "newStart": 9, "newLines": 1, "lines": ["-c", "+d"] }
            ] })),
            failed: false,
        }
    }

    fn bash() -> ToolCall {
        ToolCall {
            id: "b1".to_owned(),
            name: "Bash".to_owned(),
            input: json!({ "command": "ls" }),
            response: Some(json!({})),
            failed: false,
        }
    }

    fn press(pane: &mut CardsPane, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(pane.key(&key), KeyOutcome::Consumed, "key {name}");
        }
    }

    fn texts(pane: &mut CardsPane) -> Vec<String> {
        pane.view().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn enter_opens_an_edit_and_enter_on_a_hunk_asks_for_the_diff_there() {
        let mut pane = CardsPane::new();
        assert!(pane.update(&[bash(), edit("e1", "/w/a.rs")], "/w"));

        press(&mut pane, &["down", "enter", "down", "down"]);
        assert_eq!(
            texts(&mut pane),
            [
                "  Bash ls",
                "v Edit a.rs +2 -2",
                "    @@ -1,1 +1,1 @@",
                "    -a",
                "    +b",
                "    @@ -9,1 +9,1 @@",
                "    -c",
                "    +d",
            ]
        );
        assert_eq!(pane.take_target(), None);

        press(&mut pane, &["enter"]);
        assert_eq!(
            pane.take_target(),
            Some(HunkTarget {
                call_id: "e1".to_owned(),
                path: "/w/a.rs".to_owned(),
                hunk: 1
            })
        );
        assert_eq!(pane.take_target(), None);
    }

    #[test]
    fn left_on_a_hunk_closes_the_edit_and_a_plain_card_does_not_open() {
        let mut pane = CardsPane::new();
        pane.update(&[bash(), edit("e1", "/w/a.rs")], "/w");

        press(&mut pane, &["enter", "right", "down", "down", "left"]);
        let selected: Vec<String> = pane
            .view()
            .iter()
            .filter(|line| line.selected)
            .map(ViewLine::text)
            .collect();
        assert_eq!(selected, ["> Edit a.rs +2 -2"]);
        assert_eq!(texts(&mut pane), ["  Bash ls", "> Edit a.rs +2 -2"]);
    }

    #[test]
    fn an_unchanged_update_redraws_nothing_and_a_shorter_one_pulls_the_cursor_back() {
        let mut pane = CardsPane::new();
        let calls = [bash(), edit("e1", "/w/a.rs")];
        assert!(pane.update(&calls, "/w"));
        assert!(!pane.update(&calls, "/w"));

        press(&mut pane, &["down"]);
        assert!(pane.update(&calls[..1], "/w"));
        assert_eq!(pane.view().iter().position(|line| line.selected), Some(0));
    }

    #[test]
    fn an_empty_pane_says_so_and_shell_keys_pass_through() {
        let mut pane = CardsPane::new();
        assert_eq!(texts(&mut pane), ["no tool calls yet"]);

        let quit = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&quit), KeyOutcome::Ignored);
        assert_eq!(pane.title(), "tool calls");
    }
}
