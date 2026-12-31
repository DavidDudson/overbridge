//! Running commands and typing into a workspace are the caller's.

use std::collections::{BTreeMap, HashMap};

use ob_action::SHIP_PROMPT;
use ob_diffview::{Chunk, ChunkNote, change_request};
use ob_proto::gui::ReviewRow;

use crate::state::{Move, shifted};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThawError {
    NoRow,
    NotIceboxed(String),
}

impl std::fmt::Display for ThawError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRow => write!(out, "nothing to thaw"),
            Self::NotIceboxed(ws) => write!(out, "{ws} is not held: its tab is open"),
        }
    }
}

impl std::error::Error for ThawError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outbound {
    Type {
        ws: String,
        text: String,
        /// The review comments in `text`, as `send --notes` takes them.
        notes: Option<String>,
    },
    /// `thaw <ws> --prompt <prompt>`: the workspace is iceboxed, so it wakes with the text.
    Thaw {
        ws: String,
        prompt: String,
        notes: Option<String>,
    },
    /// `local-review clear`.
    Clear { ws: String, since: String },
    /// `review-approve` to obd: the row leaves every frontend's list until its mark is made again.
    Approve { ws: String, since: String },
}

fn notes_json(notes: &[ChunkNote]) -> String {
    notes
        .iter()
        .map(|ask| {
            serde_json::json!({
                "repo": ask.chunk.repo,
                "file": ask.chunk.file,
                "line": ask.chunk.new_start,
                "note": ask.note,
            })
        })
        .collect::<serde_json::Value>()
        .to_string()
}

fn deliver(row: &ReviewRow, text: String, notes: Option<String>) -> Outbound {
    if row.iceboxed {
        Outbound::Thaw {
            ws: row.ws.clone(),
            prompt: text,
            notes,
        }
    } else {
        Outbound::Type {
            ws: row.ws.clone(),
            text,
            notes,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReviewList {
    rows: Vec<ReviewRow>,
    selected: usize,
    kept: HashMap<String, BTreeMap<String, ChunkNote>>,
}

impl ReviewList {
    #[must_use]
    pub fn rows(&self) -> &[ReviewRow] {
        &self.rows
    }

    #[must_use]
    pub fn current(&self) -> Option<&ReviewRow> {
        self.rows.get(self.selected)
    }

    pub fn select(&mut self, step: Move) {
        self.selected = shifted(self.selected, step, self.rows.len().saturating_sub(1));
    }

    /// The selection stays on its workspace. The server's list already omits approved marks.
    pub fn replace(&mut self, rows: Vec<ReviewRow>) {
        let selected_ws = self.current().map(|row| row.ws.clone());
        self.rows = rows;
        let moved = selected_ws.and_then(|ws| self.rows.iter().position(|row| row.ws == ws));
        self.selected = moved
            .unwrap_or(self.selected)
            .min(self.rows.len().saturating_sub(1));
    }

    /// # Errors
    /// There is no row, or its tab is open (it is not iceboxed).
    pub fn thaw(&self) -> Result<String, ThawError> {
        let row = self.current().ok_or(ThawError::NoRow)?;
        if row.iceboxed {
            Ok(row.ws.clone())
        } else {
            Err(ThawError::NotIceboxed(row.ws.clone()))
        }
    }

    #[must_use]
    pub fn drop_selected(&self) -> Option<Outbound> {
        let row = self.current()?;
        Some(Outbound::Clear {
            ws: row.ws.clone(),
            since: row.since.clone(),
        })
    }

    /// False when not in the list.
    pub fn select_ws(&mut self, ws: &str) -> bool {
        match self.rows.iter().position(|row| row.ws == ws) {
            Some(index) => {
                self.selected = index;
                true
            }
            None => false,
        }
    }

    #[must_use]
    pub fn approve(&self) -> Option<Outbound> {
        Some(deliver(self.current()?, SHIP_PROMPT.to_owned(), None))
    }

    #[must_use]
    pub fn notes_of(&self, ws: &str) -> BTreeMap<String, ChunkNote> {
        self.kept.get(ws).cloned().unwrap_or_default()
    }

    pub fn keep_notes(&mut self, ws: &str, notes: BTreeMap<String, ChunkNote>) {
        self.kept.insert(ws.to_owned(), notes);
    }

    /// `None` with no notes.
    #[must_use]
    pub fn send(&self, notes: &[ChunkNote]) -> Option<Outbound> {
        if notes.is_empty() {
            return None;
        }
        Some(deliver(
            self.current()?,
            change_request(notes),
            Some(notes_json(notes)),
        ))
    }
}

/// In chunk order, only chunks with one.
#[must_use]
pub fn notes_in(chunks: &[Chunk], notes: &BTreeMap<String, ChunkNote>) -> Vec<ChunkNote> {
    chunks
        .iter()
        .filter_map(|chunk| {
            let note = &notes.get(&chunk.key())?.note;
            (!note.trim().is_empty()).then(|| ChunkNote {
                chunk: chunk.clone(),
                note: note.clone(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ob_diffview::ChunkKind;
    use pretty_assertions::assert_eq;

    use super::*;

    fn row(ws: &str, since: &str, iceboxed: bool) -> ReviewRow {
        ReviewRow {
            ws: ws.to_owned(),
            summary: String::new(),
            since: since.to_owned(),
            claims: Vec::new(),
            iceboxed,
            risks: Vec::new(),
        }
    }

    fn hunk_chunk(file: &str, new_start: u64, new_end: u64, lines: &[&str]) -> Chunk {
        Chunk {
            repo: "repo".to_owned(),
            file: file.to_owned(),
            kind: ChunkKind::Hunk,
            header: "@@ h @@".to_owned(),
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            new_start,
            new_end,
        }
    }

    #[test]
    fn list_edges_thaw_send_and_kept_notes() {
        let mut list = ReviewList::default();
        assert_eq!(list.thaw(), Err(ThawError::NoRow));
        assert_eq!(list.approve(), None);
        list.replace(vec![
            row("a", "t", true),
            row("b", "t", false),
            row("c", "t", false),
        ]);
        list.select(Move::Down(2));
        list.replace(vec![row("a", "t", true)]);
        assert_eq!(list.current().map(|found| found.ws.as_str()), Some("a"));
        assert_eq!(list.thaw(), Ok("a".to_owned()));
        let notes = [ChunkNote {
            chunk: hunk_chunk("a.rs", 1, 1, &["+x"]),
            note: "fix".to_owned(),
        }];
        assert_eq!(
            list.send(&notes),
            Some(Outbound::Thaw {
                ws: "a".to_owned(),
                prompt: change_request(&notes),
                notes: Some(r#"[{"repo":"repo","file":"a.rs","line":1,"note":"fix"}]"#.to_owned()),
            })
        );
        list.replace(Vec::new());
        assert_eq!((list.current(), list.send(&notes)), (None, None));
        list.keep_notes("a", BTreeMap::from([("k".to_owned(), notes[0].clone())]));
        assert_eq!(list.notes_of("a").get("k"), Some(&notes[0]));
        assert!(list.notes_of("b").is_empty());
    }

    #[test]
    fn approving_an_iceboxed_row_thaws_it_with_the_ship_prompt() {
        let mut list = ReviewList::default();
        list.replace(vec![row("a", "t1", false), row("b", "t1", true)]);
        list.select(Move::Down(1));
        assert_eq!(
            list.approve(),
            Some(Outbound::Thaw {
                ws: "b".to_owned(),
                prompt: "/ship-pr".to_owned(),
                notes: None
            })
        );
    }

    #[test]
    fn selection_follows_its_workspace_and_thaw_needs_an_icebox() {
        let mut list = ReviewList::default();
        list.replace(vec![row("a", "t", false), row("b", "t", false)]);
        list.select(Move::Down(1));
        list.replace(vec![
            row("c", "t", true),
            row("a", "t", false),
            row("b", "t", false),
        ]);
        assert_eq!(list.current().map(|found| found.ws.as_str()), Some("b"));
        assert_eq!(
            list.thaw().map_err(|why| why.to_string()),
            Err("b is not held: its tab is open".to_owned())
        );
        assert_eq!(
            list.drop_selected(),
            Some(Outbound::Clear {
                ws: "b".to_owned(),
                since: "t".to_owned()
            })
        );
        assert_eq!(
            list.approve(),
            Some(Outbound::Type {
                ws: "b".to_owned(),
                text: "/ship-pr".to_owned(),
                notes: None
            })
        );
    }

    #[test]
    fn notes_come_back_in_chunk_order_and_blank_ones_are_dropped() {
        let all = ["a.rs", "b.rs", "c.rs"].map(|file| hunk_chunk(file, 1, 1, &["+x"]));
        let notes: BTreeMap<String, ChunkNote> = [(2, "late"), (0, "early"), (1, "  ")]
            .into_iter()
            .map(|(at, note)| {
                let chunk = all[at].clone();
                let note = note.to_owned();
                (chunk.key(), ChunkNote { chunk, note })
            })
            .collect();
        let found: Vec<String> = notes_in(&all, &notes)
            .into_iter()
            .map(|ask| ask.note)
            .collect();
        assert_eq!(found, vec!["early".to_owned(), "late".to_owned()]);
        assert!(ReviewList::default().send(&[]).is_none());
    }
}
