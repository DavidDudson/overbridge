//! Pure state over [`ReviewList`]: keys go in, [`Effect`]s come out for the shell to run and report back. The shell draws [`ReviewView`].

use std::collections::{BTreeMap, BTreeSet};

use ob_diffview::{Chunk, ChunkKind, ChunkNote, SHIP_PROMPT, risk_of};
use ob_gui_api::{Action, Key, KeyOutcome, Pane, Size, key_name, resolve};
use ob_proto::gui::ReviewRow;

use crate::review::{Outbound, ReviewList, notes_in};
use crate::state::Move;

/// In legend order.
const LIST_KEYS: [Action; 9] = [
    Action::Down,
    Action::Up,
    Action::Top,
    Action::Bottom,
    Action::Enter,
    Action::Freeze,
    Action::Delete,
    Action::Refresh,
    Action::Quit,
];

/// Chunk view rows spent on title, place, risk, note and footer.
const CHROME_ROWS: usize = 5;
const EMPTY_REVIEW: &str = "No committed changes against the branch base";
const LOADING: &str = "Loading branch diff…";
const LOADING_WAIT: &str = "Branch diff still loading…";

/// The pane runs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Refresh,
    /// Hand the chunks to [`ReviewPane::loaded`].
    LoadDiff {
        ws: String,
    },
    /// For an iceboxed workspace.
    Thaw {
        ws: String,
    },
    /// Report the result with [`ReviewPane::delivered`].
    Run(Outbound),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Added,
    Removed,
    Context,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyLine {
    pub kind: LineKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListLine {
    pub ws: String,
    pub summary: String,
    pub since: String,
    pub iceboxed: bool,
    pub risks: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewView {
    List {
        lines: Vec<ListLine>,
        selected: usize,
        notice: String,
    },
    Chunk(Box<ChunkView>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkView {
    pub ws: String,
    pub summary: String,
    /// `chunk 2 of 5 · 1 risky · 1 note`.
    pub counts: String,
    /// `repo/file` and the hunk header.
    pub place: String,
    pub risk: Option<String>,
    pub note: Option<String>,
    pub body: Vec<BodyLine>,
    pub editing: Option<String>,
    pub notice: String,
}

#[derive(Debug)]
enum Pending {
    Approve { ws: String, since: String },
    Hide,
    Notes(Vec<String>),
}

#[derive(Debug)]
struct Open {
    ws: String,
    since: String,
    chunks: Vec<Chunk>,
    loading: bool,
    failed: Option<String>,
    at: usize,
    top: usize,
    input: Option<String>,
    notes: BTreeMap<String, ChunkNote>,
    /// Noted chunks the loaded diff no longer has, listed after its own.
    gone: BTreeSet<String>,
}

impl Open {
    fn chunk(&self) -> Option<&Chunk> {
        self.chunks.get(self.at)
    }

    /// An empty one clears it.
    fn set_note(&mut self, text: &str) {
        let Some(chunk) = self.chunk().cloned() else {
            return;
        };
        if text.is_empty() {
            self.notes.remove(&chunk.key());
        } else {
            let note = text.to_owned();
            self.notes.insert(chunk.key(), ChunkNote { chunk, note });
        }
    }

    fn go_to(&mut self, at: usize) {
        self.at = at.min(self.chunks.len().saturating_sub(1));
        self.top = 0;
    }
}

#[derive(Debug, Default)]
pub struct ReviewPane {
    list: ReviewList,
    open: Option<Open>,
    notice: String,
    pending: Option<Pending>,
    effects: Vec<Effect>,
    body_rows: usize,
    shown: Option<usize>,
}

/// Control characters in agent-written text become spaces, so they cannot move the cursor or recolour the pane.
fn safe(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn plural(count: usize, word: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {word}{suffix}")
}

impl ReviewPane {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_rows(&mut self, rows: Vec<ReviewRow>) {
        self.list.replace(rows);
    }

    /// Empties the queue.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn loaded(&mut self, ws: &str, chunks: Result<Vec<Chunk>, String>) {
        let Some(open) = self.open.as_mut().filter(|open| open.ws == ws) else {
            return;
        };
        open.loading = false;
        open.at = 0;
        open.top = 0;
        open.gone.clear();
        match chunks {
            Ok(mut found) => {
                let present: BTreeSet<String> = found.iter().map(Chunk::key).collect();
                let lost = open.notes.iter().filter(|(key, _)| !present.contains(*key));
                let (gone, kept): (BTreeSet<String>, Vec<Chunk>) = lost
                    .map(|(key, ask)| (key.clone(), ask.chunk.clone()))
                    .unzip();
                if !gone.is_empty() {
                    self.notice = format!(
                        "{} on changed chunks, listed last: send or clear",
                        plural(gone.len(), "note")
                    );
                }
                found.extend(kept);
                open.gone = gone;
                open.chunks = found;
                open.failed = None;
            }
            Err(why) => {
                open.chunks = Vec::new();
                open.failed = Some(format!("Could not load the branch diff of {ws}: {why}"));
            }
        }
    }

    #[must_use]
    pub const fn reading(&self) -> bool {
        self.open.is_some()
    }

    /// Every key is then typed text.
    #[must_use]
    pub fn noting(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.input.is_some())
    }

    /// An approval is two runs: the prompt to the workspace, then `Outbound::Approve` to obd, which hides the row for every frontend; the list drops it on the next read.
    pub fn delivered(&mut self, result: Result<(), String>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if let Err(why) = result {
            if matches!(pending, Pending::Hide) {
                self.open = None;
                self.notice = format!("Approved, but the server did not hide the row: {why}");
            } else {
                self.notice = why;
            }
            return;
        }
        match pending {
            Pending::Approve { ws, since } => {
                self.notice = format!("Approved: {ws} runs {SHIP_PROMPT}");
                self.pending = Some(Pending::Hide);
                self.effects
                    .push(Effect::Run(Outbound::Approve { ws, since }));
            }
            Pending::Hide => {
                self.open = None;
            }
            Pending::Notes(keys) => {
                if let Some(open) = self.open.as_mut() {
                    open.notes.retain(|key, _| !keys.contains(key));
                    self.list.keep_notes(&open.ws, open.notes.clone());
                    self.notice = format!("Sent {} to {}", plural(keys.len(), "note"), open.ws);
                }
            }
        }
    }

    fn say(&mut self, text: &str) {
        text.clone_into(&mut self.notice);
    }

    const fn busy(&self) -> bool {
        self.pending.is_some()
    }

    fn risks_of(&self, ws: &str) -> &[ob_proto::gui::Risk] {
        self.list
            .rows()
            .iter()
            .find(|row| row.ws == ws)
            .map_or(&[], |row| row.risks.as_slice())
    }

    /// The row is gone, or was marked again since the review opened.
    fn stale(&self) -> bool {
        self.open.as_ref().is_none_or(|open| {
            self.list
                .current()
                .is_none_or(|row| row.ws != open.ws || row.since != open.since)
        })
    }

    fn open_selected(&mut self) {
        let Some(row) = self.list.current() else {
            return;
        };
        let (ws, since) = (row.ws.clone(), row.since.clone());
        self.effects.push(Effect::LoadDiff { ws: ws.clone() });
        self.open = Some(Open {
            notes: self.list.notes_of(&ws),
            ws,
            since,
            chunks: Vec::new(),
            loading: true,
            failed: None,
            at: 0,
            top: 0,
            input: None,
            gone: BTreeSet::new(),
        });
    }

    fn leave(&mut self) {
        if let Some(open) = self.open.take() {
            self.list.keep_notes(&open.ws, open.notes);
        }
    }

    fn list_key(&mut self, name: &str) -> KeyOutcome {
        let Some(action) = resolve(&LIST_KEYS, name) else {
            return KeyOutcome::Ignored;
        };
        if !self.busy() {
            self.notice.clear();
        }
        match action {
            Action::Down => self.list.select(Move::Down(1)),
            Action::Up => self.list.select(Move::Up(1)),
            Action::Top => self.list.select(Move::Up(usize::MAX)),
            Action::Bottom => self.list.select(Move::Down(usize::MAX)),
            Action::Enter => self.open_selected(),
            Action::Freeze => match self.list.thaw() {
                Ok(ws) => self.effects.push(Effect::Thaw { ws }),
                Err(why) => self.notice = why.to_string(),
            },
            Action::Delete => {
                if let Some(out) = self.list.drop_selected() {
                    self.effects.push(Effect::Run(out));
                }
            }
            Action::Refresh => self.effects.push(Effect::Refresh),
            Action::In
            | Action::Back
            | Action::Filter
            | Action::Sort
            | Action::SortNext
            | Action::SortPrev
            | Action::SortDir
            | Action::NextTable
            | Action::PrevTable
            | Action::View
            | Action::Source
            | Action::New
            | Action::Open
            | Action::Silence
            | Action::Expand
            | Action::Fold
            | Action::Group
            | Action::Quit
            | Action::Post
            | Action::Approve
            | Action::Dismiss
            | Action::Edit
            | Action::Restart
            | Action::Item => return KeyOutcome::Ignored,
        }
        KeyOutcome::Consumed
    }

    fn note_key(&mut self, name: &str) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let Some(mut text) = open.input.take() else {
            return;
        };
        match name {
            "escape" | "ctrl-c" => return,
            "enter" => {
                open.set_note(text.trim());
                return;
            }
            "backspace" => {
                text.pop();
            }
            single if single.chars().count() == 1 => text.push_str(single),
            _ => {}
        }
        open.input = Some(text);
    }

    fn jump_risky(&mut self, forward: bool) {
        let Some(ws) = self.open.as_ref().map(|open| open.ws.clone()) else {
            return;
        };
        let risks = self.risks_of(&ws).to_vec();
        let Some(open) = self.open.as_mut() else {
            return;
        };
        let at = open.at;
        let marked = |chunk: &Chunk| risk_of(chunk, &risks).is_some();
        let found = if forward {
            open.chunks
                .iter()
                .enumerate()
                .skip(at.saturating_add(1))
                .find(|(_, chunk)| marked(chunk))
        } else {
            open.chunks
                .iter()
                .enumerate()
                .take(at)
                .rev()
                .find(|(_, chunk)| marked(chunk))
        };
        match found.map(|(index, _)| index) {
            Some(index) => open.go_to(index),
            None => self.say("No more risky chunks that way"),
        }
    }

    /// How many lines from the top one the renderer last drew whole: it wraps them, so only it knows.
    pub const fn set_shown(&mut self, lines: usize) {
        self.shown = Some(lines);
    }

    /// Stops going down once the last line shows.
    pub fn scroll(&mut self, step: Move) {
        if let Some(open) = self.open.as_mut() {
            let lines = open.chunk().map_or(0, |chunk| chunk.lines.len());
            let end_shows = self
                .shown
                .is_some_and(|shown| open.top.saturating_add(shown) >= lines);
            let max = if end_shows {
                open.top
            } else {
                lines.saturating_sub(1)
            };
            open.top = crate::state::shifted(open.top, step, max);
        }
    }

    fn approve(&mut self) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let unsent = notes_in(&open.chunks, &open.notes).len();
        if open.loading {
            self.say(LOADING_WAIT);
        } else if open.failed.is_some() {
            self.say("Part of the diff did not load, so it cannot be approved: refresh the review");
        } else if unsent > 0 {
            self.notice = format!(
                "{}: send them, or clear each with an empty line",
                plural(unsent, "unsent note")
            );
        } else if self.stale() {
            self.notice = format!(
                "{} changed since this review opened (a commit, PR or cleared mark): refresh the review",
                open.ws
            );
        } else if let Some(out) = self.list.approve() {
            self.pending = Some(Pending::Approve {
                ws: open.ws.clone(),
                since: open.since.clone(),
            });
            self.effects.push(Effect::Run(out));
        }
    }

    fn send(&mut self) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let notes = notes_in(&open.chunks, &open.notes);
        if notes.is_empty() {
            self.say("No notes to send");
        } else if self.stale() {
            self.notice = format!(
                "{} changed since this review opened: refresh the review",
                open.ws
            );
        } else if let Some(out) = self.list.send(&notes) {
            self.pending = Some(Pending::Notes(
                notes.iter().map(|ask| ask.chunk.key()).collect(),
            ));
            self.effects.push(Effect::Run(out));
        }
    }

    fn review_key(&mut self, name: &str) {
        if self.busy() {
            return;
        }
        if self.open.as_ref().is_some_and(|open| open.input.is_some()) {
            self.note_key(name);
            return;
        }
        self.notice.clear();
        let page = self
            .shown
            .unwrap_or(self.body_rows)
            .saturating_sub(1)
            .max(1);
        let at = self.open.as_ref().map_or(0, |open| open.at);
        match name {
            "]" => self.go_to(at.saturating_add(1)),
            "[" => self.go_to(at.saturating_sub(1)),
            "g" | "home" => self.go_to(0),
            "G" | "end" => self.go_to(usize::MAX),
            "}" => self.jump_risky(true),
            "{" => self.jump_risky(false),
            "j" | "down" => self.scroll(Move::Down(1)),
            "k" | "up" => self.scroll(Move::Up(1)),
            "pgdn" | " " => self.scroll(Move::Down(page)),
            "pgup" => self.scroll(Move::Up(page)),
            "c" => self.start_note(),
            "s" => self.send(),
            "y" => self.approve(),
            "r" => self.reload(),
            "q" | "escape" | "ctrl-c" => self.leave(),
            _ => {}
        }
    }

    fn go_to(&mut self, at: usize) {
        if let Some(open) = self.open.as_mut() {
            open.go_to(at);
        }
    }

    fn start_note(&mut self) {
        let Some(open) = self.open.as_mut() else {
            return;
        };
        match open.chunk().map(Chunk::key) {
            Some(key) => {
                let kept = open.notes.get(&key).map(|ask| ask.note.clone());
                open.input = Some(kept.unwrap_or_default());
            }
            None => {
                self.say("A note needs a chunk of the diff, not a failed load: refresh the review");
            }
        }
    }

    fn reload(&mut self) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let (ws, notes) = (open.ws.clone(), open.notes.clone());
        self.list.keep_notes(&ws, notes);
        if self.list.select_ws(&ws) {
            self.open_selected();
        } else {
            self.open = None;
            self.notice = format!("{ws} is no longer waiting for review");
        }
    }

    fn chunk_view(&self, open: &Open) -> ReviewView {
        let summary = self
            .list
            .rows()
            .iter()
            .find(|row| row.ws == open.ws)
            .map_or_else(String::new, |row| safe(&row.summary));
        let risky = open
            .chunks
            .iter()
            .filter(|chunk| risk_of(chunk, self.risks_of(&open.ws)).is_some())
            .count();
        let counts = format!(
            "chunk {} of {} · {risky} risky · {}",
            if open.chunks.is_empty() {
                0
            } else {
                open.at.saturating_add(1)
            },
            open.chunks.len(),
            plural(notes_in(&open.chunks, &open.notes).len(), "note"),
        );
        let chunk = open.chunk();
        let body = match chunk {
            Some(found) if found.kind == ChunkKind::Hunk => found
                .lines
                .iter()
                .skip(open.top)
                .take(self.body_rows.max(1))
                .map(|line| BodyLine {
                    kind: match line.chars().next() {
                        Some('+') => LineKind::Added,
                        Some('-') => LineKind::Removed,
                        _ => LineKind::Context,
                    },
                    text: safe(line),
                })
                .collect(),
            Some(_) => Vec::new(),
            None => vec![BodyLine {
                kind: LineKind::Context,
                text: if open.loading {
                    LOADING.to_owned()
                } else {
                    open.failed
                        .clone()
                        .unwrap_or_else(|| EMPTY_REVIEW.to_owned())
                },
            }],
        };
        ReviewView::Chunk(Box::new(ChunkView {
            ws: open.ws.clone(),
            summary,
            counts,
            place: chunk.map_or_else(String::new, |found| {
                let changed = if open.gone.contains(&found.key()) {
                    " (changed since your note)"
                } else {
                    ""
                };
                safe(&format!(
                    "{}/{} {}{changed}",
                    found.repo, found.file, found.header
                ))
            }),
            risk: chunk
                .and_then(|found| risk_of(found, self.risks_of(&open.ws)))
                .map(|risk| safe(&risk.why)),
            note: chunk
                .and_then(|found| open.notes.get(&found.key()))
                .map(|ask| safe(&ask.note)),
            body,
            editing: open.input.clone(),
            notice: self.notice.clone(),
        }))
    }
}

impl Pane<ReviewView> for ReviewPane {
    fn title(&self) -> String {
        self.open.as_ref().map_or_else(
            || "Local review".to_owned(),
            |open| format!("Local review · {}", open.ws),
        )
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if self.open.is_some() {
            self.review_key(&name);
            return KeyOutcome::Consumed;
        }
        self.list_key(&name)
    }

    fn resized(&mut self, size: Size) {
        let rows = usize::try_from(size.height).unwrap_or(usize::MAX);
        self.body_rows = rows.saturating_sub(CHROME_ROWS).max(1);
    }

    fn view(&mut self) -> ReviewView {
        if let Some(open) = &self.open {
            return self.chunk_view(open);
        }
        ReviewView::List {
            lines: self
                .list
                .rows()
                .iter()
                .map(|row| ListLine {
                    ws: row.ws.clone(),
                    summary: safe(&row.summary),
                    since: row.since.clone(),
                    iceboxed: row.iceboxed,
                    risks: row.risks.len(),
                })
                .collect(),
            selected: self
                .list
                .current()
                .and_then(|current| self.list.rows().iter().position(|row| row.ws == current.ws))
                .unwrap_or(0),
            notice: self.notice.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_gui_api::Modifiers;
    use ob_proto::gui::Risk;
    use pretty_assertions::assert_eq;

    use super::*;
    use ob_diffview::chunks_of;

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
";

    fn row(ws: &str, since: &str, iceboxed: bool, risks: Vec<Risk>) -> ReviewRow {
        ReviewRow {
            ws: ws.to_owned(),
            summary: "did it".to_owned(),
            since: since.to_owned(),
            claims: Vec::new(),
            iceboxed,
            risks,
        }
    }

    fn press(pane: &mut ReviewPane, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            pane.key(&key);
        }
    }

    fn opened(rows: Vec<ReviewRow>) -> ReviewPane {
        let mut pane = ReviewPane::new();
        pane.resized(Size {
            width: 80,
            height: 20,
        });
        pane.set_rows(rows);
        press(&mut pane, &["enter"]);
        let ws = pane
            .list
            .current()
            .map_or_else(String::new, |found| found.ws.clone());
        let chunks = chunks_of("repo", &parse_diff(DIFF).unwrap_or_default());
        pane.loaded(&ws, Ok(chunks));
        pane.take_effects();
        pane
    }

    fn counts(pane: &mut ReviewPane) -> String {
        match pane.view() {
            ReviewView::Chunk(chunk) => chunk.counts,
            ReviewView::List { .. } => "list".to_owned(),
        }
    }

    #[test]
    fn paging_moves_by_the_lines_shown_and_stops_once_the_last_one_shows() {
        let mut pane = opened(vec![row("w1", "t1", false, Vec::new())]);
        press(&mut pane, &["enter"]);
        let files = parse_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,5 @@\n+1\n+2\n+3\n+4\n+5\n",
        )
        .expect("parses");
        pane.loaded("w1", Ok(chunks_of("app", &files)));
        pane.set_shown(3);

        press(&mut pane, &["pgdn", "pgdn"]);

        let ReviewView::Chunk(chunk) = pane.view() else {
            panic!("a chunk is open");
        };
        assert_eq!(
            chunk.body.first().map(|line| line.text.as_str()),
            Some("+3")
        );
    }

    #[test]
    fn a_note_is_sent_then_the_work_is_approved_and_leaves_the_list() {
        let mut pane = ReviewPane::new();
        pane.set_rows(vec![row("w1", "t1", false, Vec::new())]);
        press(&mut pane, &["enter"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::LoadDiff {
                ws: "w1".to_owned()
            }]
        );
        let chunks = chunks_of("repo", &parse_diff(DIFF).unwrap_or_default());
        pane.loaded("w1", Ok(chunks));

        press(&mut pane, &["c", "f", "i", "x", "enter"]);
        assert_eq!(counts(&mut pane), "chunk 1 of 2 · 0 risky · 1 note");

        press(&mut pane, &["y"]);
        assert_eq!(pane.take_effects(), Vec::new());
        press(&mut pane, &["s"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::Run(Outbound::Type {
                ws: "w1".to_owned(),
                text: "The user's local review asks for changes. (1) repo/a.rs @@ -1,3 +1,4 @@ [-two | +TWO | +extra]: fix Make them, commit, then mark the work with local_review_ready again.".to_owned(),
            })]
        );
        pane.delivered(Ok(()));
        assert_eq!(counts(&mut pane), "chunk 1 of 2 · 0 risky · 0 notes");

        press(&mut pane, &["y"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::Run(Outbound::Type {
                ws: "w1".to_owned(),
                text: "/ship-pr".to_owned(),
            })]
        );
        pane.delivered(Ok(()));
        assert_eq!(
            pane.take_effects(),
            vec![Effect::Run(Outbound::Approve {
                ws: "w1".to_owned(),
                since: "t1".to_owned(),
            })]
        );
        pane.delivered(Ok(()));
        pane.set_rows(Vec::new());
        assert_eq!(
            pane.view(),
            ReviewView::List {
                lines: Vec::new(),
                selected: 0,
                notice: "Approved: w1 runs /ship-pr".to_owned(),
            }
        );
    }

    #[test]
    fn a_note_on_a_hunk_that_changed_still_blocks_approval_and_is_sent() {
        let mut pane = opened(vec![row("w1", "t1", false, Vec::new())]);
        press(&mut pane, &["c", "f", "i", "x", "enter", "r"]);
        pane.take_effects();
        let moved = DIFF.replace("@@ -1,3 +1,4 @@", "@@ -1,3 +1,5 @@");
        pane.loaded(
            "w1",
            Ok(chunks_of("repo", &parse_diff(&moved).unwrap_or_default())),
        );
        assert_eq!(counts(&mut pane), "chunk 1 of 3 · 0 risky · 1 note");

        press(&mut pane, &["y"]);
        assert_eq!(pane.take_effects(), Vec::new());
        press(&mut pane, &["G"]);
        let ReviewView::Chunk(chunk) = pane.view() else {
            panic!("the review closed");
        };
        assert_eq!(
            (chunk.place.as_str(), chunk.note.as_deref()),
            (
                "repo/a.rs @@ -1,3 +1,4 @@ (changed since your note)",
                Some("fix")
            )
        );
        press(&mut pane, &["s"]);
        assert_eq!(pane.take_effects().len(), 1);
    }

    #[test]
    fn a_refused_hide_still_closes_the_review_once_the_prompt_went() {
        let mut pane = opened(vec![row("w1", "t1", false, Vec::new())]);
        press(&mut pane, &["y"]);
        pane.delivered(Ok(()));
        drop(pane.take_effects());
        pane.delivered(Err("actions are off".to_owned()));
        assert_eq!(
            pane.view(),
            ReviewView::List {
                lines: vec![ListLine {
                    ws: "w1".to_owned(),
                    summary: "did it".to_owned(),
                    since: "t1".to_owned(),
                    iceboxed: false,
                    risks: 0,
                }],
                selected: 0,
                notice: "Approved, but the server did not hide the row: actions are off".to_owned(),
            }
        );
    }

    #[test]
    fn an_approval_of_a_review_marked_again_since_it_opened_is_refused() {
        let mut pane = opened(vec![row("w1", "t1", false, Vec::new())]);
        pane.set_rows(vec![row("w1", "t2", false, Vec::new())]);
        press(&mut pane, &["y"]);
        assert_eq!(pane.take_effects(), Vec::new());
        match pane.view() {
            ReviewView::Chunk(chunk) => assert_eq!(
                chunk.notice,
                "w1 changed since this review opened (a commit, PR or cleared mark): refresh the review"
            ),
            ReviewView::List { .. } => panic!("the review closed"),
        }
    }

    #[test]
    fn an_iceboxed_workspace_wakes_with_the_text_and_only_an_iceboxed_one_thaws() {
        let mut pane = opened(vec![row("w1", "t1", true, Vec::new())]);
        press(&mut pane, &["y"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::Run(Outbound::Thaw {
                ws: "w1".to_owned(),
                prompt: "/ship-pr".to_owned(),
            })]
        );

        let mut open_tab = ReviewPane::new();
        open_tab.set_rows(vec![row("w2", "t1", false, Vec::new())]);
        press(&mut open_tab, &["z"]);
        assert_eq!(open_tab.take_effects(), Vec::new());
        open_tab.set_rows(vec![row("w2", "t1", true, Vec::new())]);
        press(&mut open_tab, &["z"]);
        assert_eq!(
            open_tab.take_effects(),
            vec![Effect::Thaw {
                ws: "w2".to_owned()
            }]
        );
    }

    #[test]
    fn risky_chunks_are_jumped_to_and_an_escape_cancels_a_note() {
        let risk = Risk {
            repo: "repo".to_owned(),
            file: "a.rs".to_owned(),
            lines: Some((21, 21)),
            why: "touches the lock".to_owned(),
        };
        let mut pane = opened(vec![row("w1", "t1", false, vec![risk])]);
        press(&mut pane, &["}"]);
        match pane.view() {
            ReviewView::Chunk(chunk) => {
                assert_eq!(chunk.counts, "chunk 2 of 2 · 1 risky · 0 notes");
                assert_eq!(chunk.risk, Some("touches the lock".to_owned()));
            }
            ReviewView::List { .. } => panic!("the review closed"),
        }
        press(&mut pane, &["c", "x", "escape"]);
        assert_eq!(counts(&mut pane), "chunk 2 of 2 · 1 risky · 0 notes");
        press(&mut pane, &["q"]);
        assert_eq!(pane.title(), "Local review");
    }

    #[test]
    fn approval_waits_for_the_diff_and_results_land_on_the_workspace_they_were_sent_for() {
        let mut pane = ReviewPane::new();
        pane.resized(Size {
            width: 80,
            height: 20,
        });
        pane.set_rows(vec![
            row("w1", "t1", false, Vec::new()),
            row("w2", "t1", false, Vec::new()),
        ]);
        press(&mut pane, &["enter", "y"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::LoadDiff {
                ws: "w1".to_owned()
            }]
        );
        let chunks = chunks_of("repo", &parse_diff(DIFF).unwrap_or_default());
        pane.loaded("w1", Ok(chunks));
        press(&mut pane, &["y"]);
        assert_eq!(pane.take_effects().len(), 1);

        pane.set_rows(vec![row("w2", "t1", false, Vec::new())]);
        pane.delivered(Ok(()));
        assert_eq!(
            pane.take_effects(),
            vec![Effect::Run(Outbound::Approve {
                ws: "w1".to_owned(),
                since: "t1".to_owned(),
            })]
        );
        pane.delivered(Ok(()));
        pane.set_rows(vec![row("w2", "t1", false, Vec::new())]);
        let ReviewView::List { lines, .. } = pane.view() else {
            panic!("the review stayed open");
        };
        assert_eq!(
            lines
                .iter()
                .map(|line| line.ws.as_str())
                .collect::<Vec<_>>(),
            vec!["w2"]
        );
    }

    #[test]
    fn a_reload_reads_the_workspace_under_review_and_closes_when_its_row_is_gone() {
        let mut pane = opened(vec![
            row("w1", "t1", false, Vec::new()),
            row("w2", "t1", false, Vec::new()),
        ]);
        pane.set_rows(vec![
            row("w0", "t1", false, Vec::new()),
            row("w1", "t2", false, Vec::new()),
        ]);
        press(&mut pane, &["r"]);
        assert_eq!(
            pane.take_effects(),
            vec![Effect::LoadDiff {
                ws: "w1".to_owned()
            }]
        );

        pane.set_rows(vec![row("w2", "t1", false, Vec::new())]);
        press(&mut pane, &["r"]);
        assert_eq!(pane.take_effects(), Vec::new());
        assert_eq!(pane.title(), "Local review");
    }
}
