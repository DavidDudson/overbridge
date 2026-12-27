//! Running commands and typing into a workspace are the caller's.

use std::collections::{BTreeMap, HashMap};

use ob_diff::FileDiff;
use ob_proto::gui::{ReviewRow, Risk};

use crate::state::{Move, shifted};

pub const SHIP_PROMPT: &str = "/ship-pr";
const QUOTED_LINES: usize = 3;
const QUOTED_CHARS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChunkKind {
    Hunk,
    /// A rename, mode change or binary file.
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub repo: String,
    pub file: String,
    pub kind: ChunkKind,
    pub header: String,
    /// With the `+`, `-` or space prefix.
    pub lines: Vec<String>,
    pub new_start: u64,
    pub new_end: u64,
}

impl Chunk {
    /// Stable across diff reloads.
    #[must_use]
    pub fn key(&self) -> String {
        let kind = match self.kind {
            ChunkKind::Hunk => "hunk",
            ChunkKind::File => "file",
        };
        [self.repo.as_str(), &self.file, kind, &self.header].join("\0")
    }

    fn place(&self) -> String {
        let at = match self.kind {
            ChunkKind::Hunk => format!(" {}", self.header),
            ChunkKind::File => String::new(),
        };
        format!("{}/{}{at}", self.repo, self.file)
    }

    fn quoted(&self) -> String {
        self.lines
            .iter()
            .filter(|line| line.starts_with('+') || line.starts_with('-'))
            .take(QUOTED_LINES)
            .map(|line| line.chars().take(QUOTED_CHARS).collect::<String>())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// New-file range of `@@ -a,b +c,d @@`; a missing count is one line.
pub(crate) fn new_range(header: &str) -> (u64, u64) {
    let range = header
        .split_whitespace()
        .find_map(|word| word.strip_prefix('+'))
        .unwrap_or("1");
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start = start.parse::<u64>().unwrap_or(1).max(1);
    let count = count.parse::<u64>().unwrap_or(1).max(1);
    (start, start.saturating_add(count).saturating_sub(1))
}

fn file_header(file: &FileDiff) -> String {
    let status = match file.status {
        ob_diff::FileStatus::Modified => "modified".to_owned(),
        ob_diff::FileStatus::Added => "new file".to_owned(),
        ob_diff::FileStatus::Deleted => "deleted".to_owned(),
        ob_diff::FileStatus::Renamed => format!("renamed from {}", file.old_path),
    };
    let binary = file.binary.then_some("binary".to_owned());
    let mode = file.mode_change.then_some("mode changed".to_owned());
    [Some(status), binary, mode]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// One per hunk, or one for a file without hunks.
#[must_use]
pub fn chunks_of(repo: &str, files: &[FileDiff]) -> Vec<Chunk> {
    files
        .iter()
        .flat_map(|file| {
            if file.hunks.is_empty() {
                return vec![Chunk {
                    repo: repo.to_owned(),
                    file: file.path.clone(),
                    kind: ChunkKind::File,
                    header: file_header(file),
                    lines: Vec::new(),
                    new_start: 0,
                    new_end: 0,
                }];
            }
            file.hunks
                .iter()
                .map(|hunk| {
                    let (new_start, new_end) = new_range(&hunk.header);
                    Chunk {
                        repo: repo.to_owned(),
                        file: file.path.clone(),
                        kind: ChunkKind::Hunk,
                        header: hunk.header.clone(),
                        lines: hunk
                            .lines
                            .iter()
                            .map(|line| {
                                let prefix = match line.kind {
                                    ob_diff::LineKind::Context => ' ',
                                    ob_diff::LineKind::Removed => '-',
                                    ob_diff::LineKind::Added => '+',
                                };
                                format!("{prefix}{}", line.text)
                            })
                            .collect(),
                        new_start,
                        new_end,
                    }
                })
                .collect()
        })
        .collect()
}

/// Matches the file, and the lines when the risk names some.
#[must_use]
pub fn risk_of<'risks>(chunk: &Chunk, risks: &'risks [Risk]) -> Option<&'risks Risk> {
    risks.iter().find(|risk| {
        risk.repo == chunk.repo
            && risk.file == chunk.file
            && risk
                .lines
                .is_none_or(|(from, to)| from <= chunk.new_end && to >= chunk.new_start)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkNote {
    pub chunk: Chunk,
    pub note: String,
}

pub(crate) fn flat_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for ch in text.chars() {
        if ch.is_ascii_control() {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(ch);
            in_run = false;
        }
    }
    out.trim().to_owned()
}

#[must_use]
pub fn change_request(notes: &[ChunkNote]) -> String {
    let asks: Vec<String> = notes
        .iter()
        .enumerate()
        .map(|(index, ask)| {
            let quoted = ask.chunk.quoted();
            let lines = if quoted.is_empty() {
                String::new()
            } else {
                format!(" [{quoted}]")
            };
            format!(
                "({}) {}{lines}: {}",
                index.saturating_add(1),
                ask.chunk.place(),
                ask.note
            )
        })
        .collect();
    flat_line(&format!(
        "The user's local review asks for changes. {} Make them, commit, then mark the work with local_review_ready again.",
        asks.join(" ")
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThawError {
    NoRow,
    NotIceboxed(String),
}

impl std::fmt::Display for ThawError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRow => write!(out, "nothing to thaw"),
            Self::NotIceboxed(ws) => write!(out, "{ws} is not iceboxed: its tab is open"),
        }
    }
}

impl std::error::Error for ThawError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outbound {
    Type {
        ws: String,
        text: String,
    },
    /// `thaw <ws> --prompt <prompt>`: the workspace is iceboxed, so it wakes with the text.
    Thaw {
        ws: String,
        prompt: String,
    },
    /// `local-review clear`.
    Clear {
        ws: String,
    },
    /// `review-approve` to obd: the row leaves every frontend's list until its mark is made again.
    Approve {
        ws: String,
        since: String,
    },
}

fn deliver(row: &ReviewRow, text: String) -> Outbound {
    if row.iceboxed {
        Outbound::Thaw {
            ws: row.ws.clone(),
            prompt: text,
        }
    } else {
        Outbound::Type {
            ws: row.ws.clone(),
            text,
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
        Some(Outbound::Clear {
            ws: self.current()?.ws.clone(),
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
        Some(deliver(self.current()?, SHIP_PROMPT.to_owned()))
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
        Some(deliver(self.current()?, change_request(notes)))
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
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,3 +1,4 @@
 one
-two
+TWO
+extra
 three
@@ -20 +21 @@
-x
+y
diff --git a/old.rs b/new.rs
similarity index 100%
rename from old.rs
rename to new.rs
";

    fn chunks() -> Vec<Chunk> {
        chunks_of("repo", &parse_diff(DIFF).unwrap_or_default())
    }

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

    fn risk(file: &str, lines: Option<(u64, u64)>) -> Risk {
        Risk {
            repo: "repo".to_owned(),
            file: file.to_owned(),
            lines,
            why: "why".to_owned(),
        }
    }

    #[test]
    fn chunks_per_hunk_and_per_hunkless_file() {
        let found: Vec<(String, ChunkKind, String, u64, u64)> = chunks()
            .into_iter()
            .map(|chunk| {
                (
                    chunk.file,
                    chunk.kind,
                    chunk.header,
                    chunk.new_start,
                    chunk.new_end,
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (
                    "a.rs".to_owned(),
                    ChunkKind::Hunk,
                    "@@ -1,3 +1,4 @@".to_owned(),
                    1,
                    4
                ),
                (
                    "a.rs".to_owned(),
                    ChunkKind::Hunk,
                    "@@ -20 +21 @@".to_owned(),
                    21,
                    21
                ),
                (
                    "new.rs".to_owned(),
                    ChunkKind::File,
                    "renamed from old.rs".to_owned(),
                    0,
                    0
                ),
            ]
        );
    }

    #[test]
    fn risk_matches_by_file_and_overlapping_lines() {
        let all = chunks();
        let [first, second, renamed] = all.as_slice() else {
            panic!("three chunks");
        };
        let marks = [risk("a.rs", Some((21, 30))), risk("new.rs", None)];
        assert!(risk_of(first, &marks).is_none());
        assert!(risk_of(second, &marks).is_some());
        assert!(risk_of(renamed, &marks).is_some());
    }

    #[test]
    fn change_request_quotes_three_changed_lines_and_flattens_text() {
        let all = chunks();
        let notes = [
            ChunkNote {
                chunk: all[0].clone(),
                note: "rename\nthis".to_owned(),
            },
            ChunkNote {
                chunk: all[2].clone(),
                note: "why moved".to_owned(),
            },
        ];
        assert_eq!(
            change_request(&notes),
            "The user's local review asks for changes. (1) repo/a.rs @@ -1,3 +1,4 @@ [-two | +TWO | +extra]: rename this (2) repo/new.rs: why moved Make them, commit, then mark the work with local_review_ready again."
        );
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
    fn change_request_caps_quoted_lines_and_characters() {
        let long = format!("+{}", "x".repeat(200));
        let chunk = hunk_chunk(
            "a.rs",
            1,
            9,
            &[" ctx", "-one", "+two", "-three", "-four", &long],
        );
        let asked = change_request(&[ChunkNote {
            chunk,
            note: "n".to_owned(),
        }]);
        assert_eq!(
            asked,
            "The user's local review asks for changes. (1) repo/a.rs @@ h @@ [-one | +two | -three]: n Make them, commit, then mark the work with local_review_ready again."
        );
        let chunk = hunk_chunk("a.rs", 1, 9, &[&long]);
        let cut = change_request(&[ChunkNote {
            chunk,
            note: "n".to_owned(),
        }]);
        let quoted = cut.split(['[', ']']).nth(1).unwrap_or("");
        assert_eq!(quoted.chars().count(), 80);
    }

    #[test]
    fn risk_lines_overlap_at_the_edges_and_repo_must_match() {
        let chunk = hunk_chunk("a.rs", 21, 21, &[]);
        let cases = [
            (Some((1, 20)), false),
            (Some((1, 21)), true),
            (Some((21, 21)), true),
            (Some((22, 30)), false),
            (None, true),
        ];
        for (lines, want) in cases {
            assert_eq!(
                risk_of(&chunk, &[risk("a.rs", lines)]).is_some(),
                want,
                "{lines:?}"
            );
        }
        let mut other = risk("a.rs", None);
        other.repo = "elsewhere".to_owned();
        assert!(risk_of(&chunk, &[other]).is_none());
    }

    #[test]
    fn new_range_of_headers() {
        let cases = [
            ("@@ -1,3 +4,2 @@", (4, 5)),
            ("@@ -1,3 +7 @@", (7, 7)),
            ("@@ -1,3 +0,0 @@", (1, 1)),
            ("not a header", (1, 1)),
        ];
        for (header, want) in cases {
            assert_eq!(new_range(header), want, "{header}");
        }
    }

    #[test]
    fn file_headers_name_status_and_flags() {
        let added = "diff --git a/n.rs b/n.rs
new file mode 100644
--- /dev/null
+++ b/n.rs
";
        let deleted = "diff --git a/d.rs b/d.rs
deleted file mode 100644
--- a/d.rs
+++ /dev/null
";
        let found: Vec<String> = [added, deleted]
            .iter()
            .flat_map(|text| chunks_of("repo", &parse_diff(text).unwrap_or_default()))
            .map(|chunk| chunk.header)
            .collect();
        assert_eq!(found, vec!["new file".to_owned(), "deleted".to_owned()]);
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
                prompt: change_request(&notes)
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
                prompt: "/ship-pr".to_owned()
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
            Err("b is not iceboxed: its tab is open".to_owned())
        );
        assert_eq!(
            list.drop_selected(),
            Some(Outbound::Clear { ws: "b".to_owned() })
        );
        assert_eq!(
            list.approve(),
            Some(Outbound::Type {
                ws: "b".to_owned(),
                text: "/ship-pr".to_owned()
            })
        );
    }

    #[test]
    fn notes_come_back_in_chunk_order_and_blank_ones_are_dropped() {
        let all = chunks();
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
