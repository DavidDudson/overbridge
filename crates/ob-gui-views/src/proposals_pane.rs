//! Proposed changes, decided by approve, deny or a note asking for a change.
//!
//! A confirmed decision is an [`ActionCall`] (`take_call`) the shell posts to obd with the human token, bound to the revision shown:
//! a proposal that changed since is refused, never decided.

use ob_gui_api::{Highlight, Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{ProposalRow, Proposals};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use crate::call::{ActionCall, Verdict, proposal_decide_call};
use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::proposal_diff::{coloured_lines, diff_lines};
use crate::proposal_notes::{LineNotes, change_rows, line_names};
use crate::requests_pane::PaneButton;
use crate::slot::Slot;

/// The choice and the proposal it was picked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    ws: String,
    id: u64,
    rev: u64,
    verdict: Verdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PickedAll {
    ws: String,
    picks: Vec<Picked>,
    names: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditTarget {
    pub ws: String,
    pub dir: Option<String>,
    pub file: String,
    pub diff: String,
}

#[derive(Debug)]
pub struct ProposalsPane {
    slot: Slot<Proposals>,
    cursor: usize,
    scroll: usize,
    picked: Option<Picked>,
    all: Option<PickedAll>,
    /// Change-request note being written, with its proposal.
    noting: Option<(Picked, Option<usize>, String)>,
    /// The note's proposal was revised: the next send only asks for a second look.
    reread: bool,
    /// Proposals whose line notes went with a decision.
    sent: BTreeSet<(String, u64, u64)>,
    notes: BTreeMap<(String, u64, u64), LineNotes>,
    under_agent: bool,
    calls: Vec<ActionCall>,
    edit: Option<EditTarget>,
    note: Option<String>,
    wanted: Option<String>,
    syntax: Option<Box<dyn Highlight>>,
    drawn: RefCell<Drawn>,
    /// The text a line note is being typed against.
    frozen: Option<String>,
}

/// The last text coloured, since a whole file is too much to colour on every draw.
#[derive(Debug, Default)]
struct Drawn {
    of: (String, String),
    lines: Vec<ViewLine>,
}

impl ProposalsPane {
    /// `under_agent`: an agent runs this process.
    #[must_use]
    pub fn new(under_agent: bool) -> Self {
        Self {
            slot: Slot::new(),
            cursor: 0,
            scroll: 0,
            picked: None,
            all: None,
            noting: None,
            reread: false,
            sent: BTreeSet::new(),
            notes: BTreeMap::new(),
            under_agent,
            calls: Vec::new(),
            edit: None,
            note: None,
            wanted: None,
            syntax: None,
            drawn: RefCell::default(),
            frozen: None,
        }
    }

    /// Colours the unchanged lines of a proposed diff; plain without it.
    #[must_use]
    pub fn with_highlight(self, syntax: Box<dyn Highlight>) -> Self {
        Self {
            syntax: Some(syntax),
            ..self
        }
    }

    #[must_use]
    pub const fn view_key() -> ViewKey {
        ViewKey::Proposals
    }

    /// Returns whether to redraw. The cursor follows its proposal; a choice for one that changed or left is dropped, and a note being written is kept.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.row().map(|row| (row.ws.clone(), row.id, row.rev));
        let changed = self.slot.refresh(fetch, &Self::view_key());
        let followed = before.as_ref().and_then(|(ws, id, _rev)| {
            self.slot
                .model()?
                .rows
                .iter()
                .position(|row| &row.ws == ws && row.id == *id)
        });
        if let Some(index) = followed {
            self.cursor = index;
        } else {
            let len = self.slot.model().map_or(0, |model| model.rows.len());
            self.cursor = step(self.cursor, 0, len);
        }
        let opened = before != self.row().map(|row| (row.ws.clone(), row.id, row.rev));
        if self
            .all
            .as_ref()
            .is_some_and(|all| self.row().is_none_or(|row| row.ws != all.ws))
        {
            self.all = None;
        }
        if self
            .picked
            .as_ref()
            .is_some_and(|picked| !self.current(picked))
        {
            self.picked = None;
        }
        let dropped = self.drop_unlisted_notes();
        if opened {
            self.scroll = self.opening();
        }
        self.follow_note();
        if dropped > 0 {
            let plural = if dropped == 1 { "" } else { "s" };
            let said =
                format!("A proposal changed or is gone: dropped {dropped} line note{plural}");
            self.note = Some(match self.note.take() {
                Some(other) if self.noting.is_some() => format!("{other}. {said}"),
                _ => said,
            });
        }
        self.land();

        changed
    }

    /// Forgets the line notes on proposals no longer listed, and counts those never sent.
    fn drop_unlisted_notes(&mut self) -> usize {
        let Some(model) = self.slot.model() else {
            return 0;
        };
        let gone: Vec<_> = self
            .notes
            .keys()
            .filter(|(ws, id, rev)| {
                !model
                    .rows
                    .iter()
                    .any(|row| &row.ws == ws && row.id == *id && row.rev == *rev)
            })
            .cloned()
            .collect();
        gone.iter()
            .filter_map(|key| {
                let notes = self.notes.remove(key)?;
                (!self.sent.contains(key)).then_some(notes.len())
            })
            .sum()
    }

    /// Moves a note whose proposal changed to what is listed now, keeping its text. A line note whose line is gone becomes a note on the whole proposal.
    fn follow_note(&mut self) {
        let Some((picked, at, text)) = self.noting.take() else {
            return;
        };
        if self.current(&picked) {
            self.noting = Some((picked, at, text));
            return;
        }
        let listed = self.slot.model().and_then(|model| {
            model
                .rows
                .iter()
                .find(|row| row.ws == picked.ws && row.id == picked.id)
        });
        let old = at.zip(self.frozen.take()).and_then(|(at, frozen)| {
            let line = frozen.lines().nth(at)?.to_owned();
            let name = line_names(&frozen).into_iter().nth(at)??;
            Some((at, line, name))
        });
        let moved = listed.zip(old.as_ref()).and_then(|(row, (at, line, _))| {
            let seen = row.whole.as_deref().unwrap_or(&row.diff);
            let found = seen
                .lines()
                .enumerate()
                .filter(|(_, other)| other == line)
                .min_by_key(|(index, _)| index.abs_diff(*at))?
                .0;
            Some((found, seen.to_owned()))
        });
        let rev = listed.map(|row| row.rev);
        self.reread = rev.is_some();
        self.note = Some(if self.reread {
            "The proposal changed: your text is kept, read it again".to_owned()
        } else {
            GONE.to_owned()
        });
        let picked = Picked {
            rev: rev.unwrap_or(picked.rev),
            ..picked
        };
        self.noting = Some(match (moved, old) {
            (Some((found, seen)), _) => {
                self.frozen = Some(seen);
                self.scroll = found;
                (picked, Some(found), text)
            }
            (None, Some((_, _, name))) if !text.trim().is_empty() => {
                (picked, None, format!("{name}: {text}"))
            }
            (None, _) => (picked, None, text),
        });
    }

    pub fn select_workspace(&mut self, ws: &str) {
        self.wanted = Some(ws.to_owned());
        self.land();
    }

    /// Moves to the first pending row of a workspace that `listed` lacks.
    pub fn select_outside(&mut self, listed: &BTreeSet<String>) {
        let outside = self.slot.model().and_then(|model| {
            model
                .rows
                .iter()
                .find(|row| !listed.contains(&row.ws) && row.status == "pending")
                .map(|row| row.ws.clone())
        });
        if let Some(ws) = outside {
            self.select_workspace(&ws);
        }
    }

    fn land(&mut self) {
        if self.noting.is_some() {
            self.wanted = None;
            return;
        }
        let Some(model) = self.slot.model() else {
            return;
        };
        let Some(ws) = self.wanted.take() else {
            return;
        };
        let of_ws = |row: &ProposalRow| row.ws == ws;
        let found = model
            .rows
            .iter()
            .position(|row| of_ws(row) && row.status == "pending")
            .or_else(|| model.rows.iter().position(of_ws));
        if let Some(index) = found.filter(|index| *index != self.cursor) {
            self.cursor = index;
            self.scroll = self.opening();
            self.picked = None;
            self.all = None;
        }
    }

    #[must_use]
    pub fn waiting_in(&self, ws: &str) -> usize {
        self.slot.model().map_or(0, |model| {
            model
                .rows
                .iter()
                .filter(|row| row.ws == ws && row.status == "pending")
                .count()
        })
    }

    /// What waits and none of `listed` owns.
    #[must_use]
    pub fn waiting_outside(&self, listed: &BTreeSet<String>) -> usize {
        self.slot.model().map_or(0, |model| {
            model
                .rows
                .iter()
                .filter(|row| !listed.contains(&row.ws) && row.status == "pending")
                .count()
        })
    }

    #[must_use]
    pub const fn wants_escape(&self) -> bool {
        self.picked.is_some() || self.all.is_some() || self.noting.is_some()
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    #[must_use]
    pub fn anchor(&self) -> usize {
        if let Some((_picked, Some(row), _text)) = &self.noting {
            return self.shown_at(*row);
        }
        if self.scroll == 0 {
            return 0;
        }
        let lead = if self.row().is_some_and(|row| row.whole.is_some()) {
            CONTEXT_ABOVE
        } else {
            0
        };

        self.shown_at(self.scroll.saturating_sub(lead))
    }

    /// Where `row` of the diff sits in [`Self::body`].
    fn shown_at(&self, row: usize) -> usize {
        let above = self.line_notes().map_or(0, |notes| notes.above(row));

        row.saturating_add(above)
    }

    /// What the proposal is drawn and noted from: the text its notes were taken on, else the whole file, else the hunks.
    fn text_of<'a>(&'a self, row: &'a ProposalRow) -> &'a str {
        if let (Some((_picked, Some(_), _text)), Some(frozen)) = (&self.noting, &self.frozen) {
            return frozen;
        }
        self.notes
            .get(&(row.ws.clone(), row.id, row.rev))
            .and_then(LineNotes::seen)
            .or(row.whole.as_deref())
            .unwrap_or(&row.diff)
    }

    fn text(&self) -> &str {
        self.row().map_or("", |row| self.text_of(row))
    }

    /// The line a proposal opens on: the first change of its whole file.
    fn opening(&self) -> usize {
        self.row()
            .filter(|row| row.whole.is_some())
            .and_then(|row| change_rows(self.text_of(row)).first().copied())
            .unwrap_or_default()
    }

    fn step_change(&mut self, forward: bool) {
        let rows = change_rows(self.text());
        let next = if forward {
            rows.into_iter().find(|row| *row > self.scroll)
        } else {
            rows.into_iter().rev().find(|row| *row < self.scroll)
        };
        self.note = None;
        self.scroll = next.unwrap_or(self.scroll);
    }

    fn line_notes(&self) -> Option<&LineNotes> {
        let row = self.row()?;

        self.notes.get(&(row.ws.clone(), row.id, row.rev))
    }

    /// The decision the user confirmed since the last call, once.
    pub fn take_call(&mut self) -> Vec<ActionCall> {
        std::mem::take(&mut self.calls)
    }

    pub const fn take_edit(&mut self) -> Option<EditTarget> {
        self.edit.take()
    }

    /// While true, the shell gives typed text to [`Self::insert`].
    #[must_use]
    pub const fn writing(&self) -> bool {
        self.noting.is_some()
    }

    pub fn insert(&mut self, text: &str) {
        if let Some((_picked, _row, note)) = &mut self.noting {
            note.extend(text.chars().filter(|ch| !ch.is_control()));
        }
    }

    fn erase(&mut self) {
        if let Some((_picked, _row, text)) = &mut self.noting {
            text.pop();
        }
    }

    fn row(&self) -> Option<&ProposalRow> {
        self.slot.model()?.rows.get(self.cursor)
    }

    /// Still listed at the revision the user saw.
    fn current(&self, picked: &Picked) -> bool {
        self.slot.model().is_some_and(|model| {
            model
                .rows
                .iter()
                .any(|row| row.ws == picked.ws && row.id == picked.id && row.rev == picked.rev)
        })
    }

    fn pick(&self, verdict: Verdict) -> Option<Picked> {
        let row = self.row()?;

        Some(Picked {
            ws: row.ws.clone(),
            id: row.id,
            rev: row.rev,
            verdict,
        })
    }

    fn move_cursor(&mut self, delta: isize) {
        let len = self.slot.model().map_or(0, |model| model.rows.len());
        self.cursor = step(self.cursor, delta, len);
        self.scroll = self.opening();
        self.note = None;
        self.picked = None;
        self.all = None;
    }

    fn scroll_diff(&mut self, delta: isize) {
        let len = self.text().lines().count();
        self.note = None;
        self.scroll = step(self.scroll, delta, len);
    }

    /// Says why when the proposal shown was already sent back.
    fn sent_back(&mut self) -> bool {
        let sent_back = self.row().is_some_and(|row| row.status != "pending");
        if sent_back {
            self.note = Some(SENT_BACK.to_owned());
        }

        sent_back
    }

    fn choose(&mut self, verdict: Verdict) {
        self.note = None;
        self.all = None;
        self.picked = None;
        if !self.sent_back() {
            self.picked = self.pick(verdict);
        }
    }

    fn choose_all(&mut self) {
        self.note = None;
        self.picked = None;
        self.all = self.pick_all();
    }

    fn pick_all(&self) -> Option<PickedAll> {
        let ws = &self.row()?.ws;
        let pending: Vec<&ProposalRow> = self
            .slot
            .model()?
            .rows
            .iter()
            .filter(|row| &row.ws == ws && row.status == "pending" && row.kind != "reply")
            .collect();
        let names = pending
            .iter()
            .map(|row| format!("#{} {} · {}", row.id, row.file, row.kind))
            .collect();
        let picks: Vec<Picked> = pending
            .iter()
            .map(|row| Picked {
                ws: row.ws.clone(),
                id: row.id,
                rev: row.rev,
                verdict: Verdict::Approve,
            })
            .collect();

        (!picks.is_empty()).then(|| PickedAll {
            ws: ws.clone(),
            picks,
            names,
        })
    }

    fn start_note(&mut self) {
        self.note = None;
        self.picked = None;
        self.all = None;
        if self.sent_back() {
            return;
        }
        self.noting = self
            .pick(Verdict::Change(String::new()))
            .map(|picked| (picked, None, String::new()));
    }

    fn start_line_note(&mut self) {
        if self.sent_back() {
            return;
        }
        let at = self.scroll;
        let named = line_names(self.text()).get(at).is_some_and(Option::is_some);
        if !named {
            self.note = Some("Move to a line of the change first".to_owned());
            return;
        }
        let text = self
            .line_notes()
            .and_then(|notes| notes.get(at))
            .unwrap_or_default()
            .to_owned();
        self.note = None;
        self.picked = None;
        self.all = None;
        self.frozen = Some(self.text().to_owned());
        self.noting = self
            .pick(Verdict::Change(String::new()))
            .map(|picked| (picked, Some(at), text));
    }

    fn discard_line_note(&mut self) {
        let Some(row) = self.row() else {
            return;
        };
        let key = (row.ws.clone(), row.id, row.rev);
        if let Some(notes) = self.notes.get_mut(&key) {
            notes.discard(self.scroll);
        }
    }

    fn call(&self, picked: &Picked) -> ActionCall {
        let mut call = call_for(picked);
        let lines = self.row_of(picked).and_then(|row| {
            let key = (row.ws.clone(), row.id, row.rev);
            self.notes.get(&key)?.message()
        });
        if let Some(lines) = lines {
            let text = match &picked.verdict {
                Verdict::Change(asked) if !asked.trim().is_empty() => format!("{asked}; {lines}"),
                Verdict::Approve | Verdict::Deny | Verdict::Change(_) => lines,
                Verdict::Rewrite(body) => body.clone(),
                Verdict::Edit => return call,
            };
            call.args.insert("note".to_owned(), text.into());
        }

        call
    }

    fn row_of(&self, picked: &Picked) -> Option<&ProposalRow> {
        self.slot
            .model()?
            .rows
            .iter()
            .find(|row| row.ws == picked.ws && row.id == picked.id && row.rev == picked.rev)
    }

    fn edit_row(&mut self) {
        if self.row().is_some_and(|row| row.kind == "reply") {
            self.start_edit();
        } else if self.line_notes().is_some_and(|notes| notes.len() > 0) {
            self.note = Some("An edit sends no line notes: discard them with x first".to_owned());
        } else {
            self.choose(Verdict::Edit);
        }
    }

    fn start_edit(&mut self) {
        if !self.editable_reply() {
            return;
        }
        let Some(body) = self.row().map(|row| reply_body(&row.diff)) else {
            return;
        };
        self.note = None;
        self.picked = None;
        self.all = None;
        self.noting = self
            .pick(Verdict::Rewrite(String::new()))
            .map(|picked| (picked, None, body));
    }

    fn editable_reply(&self) -> bool {
        self.row()
            .is_some_and(|row| row.kind == "reply" && row.status == "pending")
    }

    fn confirm(&mut self) {
        if let Some(all) = self.all.take() {
            self.send_all(&all);
            return;
        }
        let Some(picked) = self.picked.take() else {
            self.note = Some("Pick a proposal and a choice first".to_owned());
            return;
        };
        self.send(&picked);
    }

    fn send(&mut self, picked: &Picked) {
        if self.under_agent {
            self.note = Some(UNDER_AGENT.to_owned());
        } else if !self.current(picked) {
            self.note = Some("The proposal changed or is gone: read it again".to_owned());
        } else {
            self.mark_sent(picked);
            self.calls.push(self.call(picked));
            self.edit = self.edit_target(picked);
            self.note = None;
        }
    }

    fn edit_target(&self, picked: &Picked) -> Option<EditTarget> {
        let row = self.row().filter(|_| picked.verdict == Verdict::Edit)?;

        Some(EditTarget {
            ws: row.ws.clone(),
            dir: row.dir.clone(),
            file: row.file.clone(),
            diff: row.diff.clone(),
        })
    }

    fn send_all(&mut self, all: &PickedAll) {
        if self.under_agent {
            self.note = Some(UNDER_AGENT.to_owned());
            return;
        }
        let (current, stale): (Vec<&Picked>, Vec<&Picked>) =
            all.picks.iter().partition(|picked| self.current(picked));
        for picked in &current {
            self.mark_sent(picked);
        }
        let calls: Vec<ActionCall> = current
            .into_iter()
            .map(|picked| self.call(picked))
            .collect();
        self.calls.extend(calls);
        self.note = (!stale.is_empty()).then(|| {
            format!(
                "Skipped {} of {}: changed or gone, read again",
                numbers(stale.into_iter()),
                all.ws
            )
        });
    }

    fn mark_sent(&mut self, picked: &Picked) {
        if !matches!(picked.verdict, Verdict::Rewrite(_)) {
            self.sent.insert((picked.ws.clone(), picked.id, picked.rev));
        }
    }

    /// obd refused a decision, so its line notes did not arrive.
    pub fn refused(&mut self, decisions: &[(String, u64, u64)]) {
        for decision in decisions {
            self.sent.remove(decision);
        }
    }

    fn finish_note(&mut self) {
        let gone = self
            .noting
            .as_ref()
            .is_some_and(|(picked, _row, _text)| !self.current(picked));
        if gone {
            self.note = Some(GONE.to_owned());
            return;
        }
        if std::mem::take(&mut self.reread) {
            self.note = Some("Read the new revision, then send it again".to_owned());
            return;
        }
        let Some((mut picked, row, text)) = self.noting.take() else {
            return;
        };
        let rewrite = matches!(picked.verdict, Verdict::Rewrite(_));
        if let Some(row) = row {
            let seen = self.frozen.take().unwrap_or_else(|| self.text().to_owned());
            let key = (picked.ws, picked.id, picked.rev);
            self.notes.entry(key).or_default().keep(row, &text, &seen);
            self.note = None;
            return;
        }
        if text.trim().is_empty()
            && (rewrite || self.line_notes().is_none_or(|notes| notes.len() == 0))
        {
            let asked = if rewrite {
                "Write the reply first"
            } else {
                "Write what to change first"
            };
            self.note = Some(asked.to_owned());
            self.noting = Some((picked, None, text));
            return;
        }
        picked.verdict = if rewrite {
            Verdict::Rewrite(text)
        } else {
            Verdict::Change(text)
        };
        self.send(&picked);
    }

    /// All of it in one list: [`Self::head`], [`Self::body`], then [`Self::foot`].
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        [self.head(), self.body(), self.foot()].concat()
    }

    /// The buttons for what can be done now, each pressing one of this pane's keys. A proposal that is not pending offers none.
    #[must_use]
    pub fn buttons(&self) -> Vec<PaneButton> {
        let button = |label, key| PaneButton { label, key };
        if self.noting.is_some() {
            return vec![button("Send", "enter"), button("Cancel", "escape")];
        }
        if self.picked.is_some() || self.all.is_some() {
            return vec![button("Confirm", "y"), button("Cancel", "escape")];
        }
        let Some(row) = self.row().filter(|row| row.status == "pending") else {
            return Vec::new();
        };
        let edit = if row.kind == "reply" {
            "Edit reply"
        } else {
            "Edit"
        };

        [
            Some(button("Approve", "a")),
            self.pick_all().map(|_| button("Approve all", "Y")),
            Some(button("Deny", "d")),
            Some(button("Request change", "c")),
            Some(button("Note on line", "n")),
            Some(button(edit, "e")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Writes a note on the line drawn at `shown` of [`Self::body`].
    pub fn note_at(&mut self, shown: usize) {
        if self.noting.is_some() || self.row().is_none_or(|row| row.status != "pending") {
            return;
        }
        let rows = self.text().lines().count();
        let Some(at) = (0..rows).find(|at| self.shown_at(*at) == shown) else {
            return;
        };
        if line_names(self.text()).get(at).is_some_and(Option::is_some) {
            self.scroll = at;
            self.start_line_note();
        }
    }

    /// Which proposal this is, to keep above the scrolled text.
    #[must_use]
    pub fn head(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let Some(model) = self.slot.model() else {
            if out.is_empty() {
                out.push(ViewLine::plain("Loading proposals…", Token::InkMuted));
            }
            return out;
        };
        match self.row() {
            None => out.push(ViewLine::plain("No pending proposals", Token::InkMuted)),
            Some(row) => out.extend(header(row, self.cursor, model.rows.len())),
        }

        out
    }

    /// The change, in its file where obd could read it.
    #[must_use]
    pub fn body(&self) -> Vec<ViewLine> {
        self.row().map_or_else(Vec::new, |row| self.noted_diff(row))
    }

    /// What is being asked, to keep below the scrolled text.
    #[must_use]
    pub fn foot(&self) -> Vec<ViewLine> {
        let mut out = Vec::new();
        if self.row().is_some() {
            out.push(ViewLine::plain("", Token::Ink));
            let listed = self.all.iter().flat_map(|all| &all.names);
            out.extend(listed.map(|name| ViewLine::plain(name.clone(), Token::Ink)));
            let prompt = self.prompt();
            out.extend(
                prompt
                    .split('\n')
                    .filter(|line| !line.is_empty())
                    .map(|line| ViewLine::plain(line, Token::InkBright)),
            );
        }
        if let Some(note) = &self.note {
            out.push(ViewLine::plain(format!("! {note}"), Token::StatusFailed));
        }

        out
    }

    /// Whether the proposal shown is in its whole file.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.row().is_some_and(|row| row.whole.is_some())
    }

    fn coloured(&self, row: &ProposalRow) -> Vec<ViewLine> {
        let diff = self.text_of(row);
        let mut drawn = self.drawn.borrow_mut();
        if drawn.of.0 != row.file || drawn.of.1 != diff {
            drawn.lines = match &self.syntax {
                // A reply's text is prose, not the file's source.
                Some(syntax) if row.kind != "reply" => {
                    coloured_lines(diff, &row.file, syntax.as_ref())
                }
                _ => diff_lines(diff),
            };
            drawn.of = (row.file.clone(), diff.to_owned());
        }

        drawn.lines.clone()
    }

    fn noted_diff(&self, row: &ProposalRow) -> Vec<ViewLine> {
        let names = line_names(self.text_of(row));
        let writing = match &self.noting {
            Some((_picked, Some(row), text)) => Some((*row, text.as_str())),
            _ => None,
        };
        let kept = self.line_notes();
        let mut out = Vec::new();

        for (index, mut line) in self.coloured(row).into_iter().enumerate() {
            line.selected = index == self.scroll;
            out.push(line);
            let name = names
                .get(index)
                .and_then(Option::as_deref)
                .unwrap_or_default();
            if let Some((_row, text)) = writing.filter(|(row, _text)| *row == index) {
                out.push(ViewLine::plain(
                    format!("  your note on {name}: {text}"),
                    Token::InkBright,
                ));
            } else if let Some(text) = kept.and_then(|notes| notes.get(index)) {
                out.push(ViewLine::plain(
                    format!("  note on {name}: {text}"),
                    Token::InkBright,
                ));
            }
        }

        out
    }

    fn noted_in(&self, all: &PickedAll) -> usize {
        all.picks
            .iter()
            .filter_map(|picked| self.notes.get(&(picked.ws.clone(), picked.id, picked.rev)))
            .map(LineNotes::len)
            .sum()
    }

    fn prompt(&self) -> String {
        let noted = with_notes(self.line_notes().map_or(0, LineNotes::len));
        if let Some((_picked, Some(_row), _text)) = &self.noting {
            "note on the line".to_owned()
        } else if let Some((picked, None, text)) = &self.noting {
            if matches!(picked.verdict, Verdict::Rewrite(_)) {
                format!("reply: {text}")
            } else {
                format!("change: {text}{noted}")
            }
        } else if let Some(all) = &self.all {
            all_prompt(all, self.noted_in(all))
        } else {
            match self.picked.as_ref().map(|picked| &picked.verdict) {
                None => String::new(),
                Some(Verdict::Approve) => format!("approve{noted}?"),
                Some(Verdict::Deny) => format!("deny{noted}?"),
                Some(Verdict::Edit) => "apply it and open the editor?".to_owned(),
                Some(Verdict::Change(_note)) => "ask for a change?".to_owned(),
                Some(Verdict::Rewrite(_body)) => "save the reply?".to_owned(),
            }
        }
    }
}

fn header(row: &ProposalRow, index: usize, total: usize) -> Vec<ViewLine> {
    let revision = if row.rev > 0 {
        format!(" · revision {}", row.rev)
    } else {
        String::new()
    };
    let applied = if row.applied {
        " · already in the tree"
    } else {
        ""
    };
    let mut out = vec![
        ViewLine {
            spans: vec![
                Span::new(row.file.clone(), Token::InkBright),
                Span::new(
                    format!("{} of {total}", index.saturating_add(1)),
                    Token::InkMuted,
                ),
            ],
            selected: false,
        },
        ViewLine::plain(
            format!("{}#{} · {}{revision}{applied}", row.ws, row.id, row.kind),
            Token::InkMuted,
        ),
    ];
    if let Some(dir) = &row.dir {
        out.push(ViewLine::plain(format!("in    {dir}"), Token::InkMuted));
    }
    out.push(ViewLine::plain(
        format!("why   {}", row.why),
        Token::InkMuted,
    ));
    let view = match (&row.whole, &row.unshown) {
        (Some(whole), _) => Some(format!("view  whole file · {}", changes(whole))),
        (None, Some(why)) => Some(format!("view  hunks only: {why}")),
        (None, None) => None,
    };
    out.extend(view.map(|view| ViewLine::plain(view, Token::InkMuted)));
    if let Some(note) = &row.note {
        out.push(ViewLine::plain(format!("asked {note}"), Token::InkMuted));
    }
    if let Some(error) = &row.error {
        out.push(ViewLine::plain(
            format!("Could not apply: {error}"),
            Token::StatusFailed,
        ));
    }
    out.push(ViewLine::plain("", Token::Ink));

    out
}

fn changes(diff: &str) -> String {
    match change_rows(diff).len() {
        1 => "1 change".to_owned(),
        many => format!("{many} changes"),
    }
}

fn reply_body(diff: &str) -> String {
    diff.lines()
        .filter_map(|line| line.strip_prefix('+'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines kept above the change a whole file is scrolled to.
const CONTEXT_ABOVE: usize = 3;

const GONE: &str = "The proposal is gone: your text is kept";

const SENT_BACK: &str = "Already sent back: wait for the revision";

const UNDER_AGENT: &str = "An agent runs this window: proposals are for the user";

fn call_for(picked: &Picked) -> ActionCall {
    proposal_decide_call(&picked.ws, picked.id, picked.rev, &picked.verdict)
}

fn with_notes(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => " with 1 note".to_owned(),
        many => format!(" with {many} notes"),
    }
}

fn all_prompt(all: &PickedAll, noted: usize) -> String {
    format!(
        "approve all {} of {} ({}){}?",
        all.picks.len(),
        all.ws,
        numbers(all.picks.iter()),
        with_notes(noted)
    )
}

fn numbers<'a>(picks: impl Iterator<Item = &'a Picked>) -> String {
    picks
        .map(|picked| format!("#{}", picked.id))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Pane<Vec<ViewLine>> for ProposalsPane {
    fn title(&self) -> String {
        "Proposals".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if self.noting.is_some() {
            match name.as_str() {
                "enter" => self.finish_note(),
                "escape" => {
                    self.noting = None;
                    self.reread = false;
                    self.note = None;
                }
                "backspace" => self.erase(),
                _other => {}
            }
            return KeyOutcome::Consumed;
        }
        match name.as_str() {
            "]" => self.move_cursor(1),
            "[" => self.move_cursor(-1),
            "j" | "down" => self.scroll_diff(1),
            "k" | "up" => self.scroll_diff(-1),
            "a" => self.choose(Verdict::Approve),
            "Y" => self.choose_all(),
            "d" => self.choose(Verdict::Deny),
            "c" => self.start_note(),
            "n" => self.start_line_note(),
            "J" => self.step_change(true),
            "K" => self.step_change(false),
            "x" => self.discard_line_note(),
            "e" => self.edit_row(),
            "y" => self.confirm(),
            "escape" => {
                self.note = None;
                self.picked = None;
                self.all = None;
            }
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
    use rstest::rstest;

    use super::*;
    use crate::fetch::FetchError;

    struct Served(String);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
        }
    }

    fn row(ws: &str, id: u64, rev: u64) -> ProposalRow {
        ProposalRow {
            ws: ws.to_owned(),
            id,
            rev,
            dir: None,
            file: "README.md".to_owned(),
            kind: "docs".to_owned(),
            why: "document it".to_owned(),
            diff: "@@ -1 +1,2 @@\n a\n+b".to_owned(),
            status: "pending".to_owned(),
            note: None,
            applied: false,
            error: None,
            whole: None,
            unshown: None,
        }
    }

    fn serve(pane: &mut ProposalsPane, rows: Vec<ProposalRow>) {
        let body = serde_json::to_string(&Proposals { rows }).unwrap_or_default();
        pane.refresh(&Served(body));
    }

    fn pane_with(rows: Vec<ProposalRow>, under_agent: bool) -> ProposalsPane {
        let mut pane = ProposalsPane::new(under_agent);
        serve(&mut pane, rows);
        pane
    }

    #[test]
    fn selecting_outside_moves_to_the_first_pending_row_no_listed_workspace_owns() {
        let rows = vec![row("ws1", 1, 1), row("@root", 2, 1)];
        let mut pane = pane_with(rows, false);

        pane.select_outside(&["ws1".to_owned()].into());

        assert_eq!(pane.cursor(), 1);
    }

    fn press(pane: &mut ProposalsPane, names: &[&str]) {
        for name in names {
            pane.key(&Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn texts(pane: &ProposalsPane) -> Vec<String> {
        pane.lines().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn a_decision_is_a_call_only_after_choice_and_confirm_at_the_shown_revision() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["a"]);
        assert_eq!(pane.take_call(), []);
        press(&mut pane, &["y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 3, 2, &Verdict::Approve)]
        );
        assert_eq!(pane.take_call(), []);
    }

    #[test]
    fn deny_and_cancel() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["d", "escape", "y"]);
        assert_eq!(pane.take_call(), []);
        press(&mut pane, &["d", "y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 3, 2, &Verdict::Deny)]
        );
    }

    #[rstest]
    #[case::approve("a", "approve")]
    #[case::deny("d", "deny")]
    fn kept_line_notes_go_with_the_decision(#[case] key: &str, #[case] verdict: &str) {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["j", "j", "n"]);
        pane.insert("say which clock");
        press(&mut pane, &["enter", key, "y"]);

        let sent = pane.take_call();
        assert_eq!(
            sent.first()
                .map(|call| (&call.args["verdict"], &call.args["note"])),
            Some((&verdict.into(), &"line 2: say which clock".into()))
        );
    }

    #[test]
    fn a_change_request_carries_its_text_and_the_line_notes() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["j", "n"]);
        pane.insert("keep");
        press(&mut pane, &["enter", "c"]);
        pane.insert("shorter");
        press(&mut pane, &["enter"]);

        let sent = pane.take_call();
        assert_eq!(
            sent.first().map(|call| &call.args["note"]),
            Some(&"shorter; line 1: keep".into())
        );
    }

    #[test]
    fn a_discarded_note_and_a_cancelled_one_are_not_sent() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["j", "n"]);
        pane.insert("gone");
        press(&mut pane, &["enter", "x", "j", "n"]);
        pane.insert("never kept");
        press(&mut pane, &["escape", "a", "y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 3, 2, &Verdict::Approve)]
        );
    }

    #[test]
    fn a_kept_note_is_shown_under_its_line_until_the_proposal_is_revised() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["j", "j", "n"]);
        pane.insert("why");
        press(&mut pane, &["enter"]);
        let shown = texts(&pane);
        serve(&mut pane, vec![row("ws1", 3, 3)]);

        let at = shown
            .iter()
            .position(|line| line == "+b")
            .unwrap_or_default();
        assert_eq!(
            shown.get(at.saturating_add(1)).map(String::as_str),
            Some("  note on line 2: why")
        );
        assert!(
            !texts(&pane)
                .iter()
                .any(|line| line.contains("note on line 2:"))
        );
    }

    fn in_file(whole: &str) -> ProposalRow {
        ProposalRow {
            whole: Some(whole.to_owned()),
            ..row("ws1", 3, 2)
        }
    }

    const WHOLE: &str = "@@ -1,7 +1,8 @@\n a\n b\n c\n d\n e\n+f\n g\n-h\n+H";

    fn selected(pane: &ProposalsPane) -> Option<String> {
        pane.body()
            .iter()
            .find(|line| line.selected)
            .map(ViewLine::text)
    }

    #[test]
    fn a_whole_file_opens_on_its_first_change_and_steps_between_them() {
        let mut pane = pane_with(vec![in_file(WHOLE)], false);

        let opened = (selected(&pane), pane.anchor());
        press(&mut pane, &["J"]);
        let next = selected(&pane);
        press(&mut pane, &["J"]);
        let last = selected(&pane);
        press(&mut pane, &["K"]);

        assert_eq!(opened, (Some("+f".to_owned()), 3));
        assert_eq!(
            (next, last, selected(&pane)),
            (
                Some("-h".to_owned()),
                Some("-h".to_owned()),
                Some("+f".to_owned())
            )
        );
    }

    #[test]
    fn a_note_keeps_its_line_when_the_file_moves_under_it() {
        let mut pane = pane_with(vec![in_file(WHOLE)], false);

        press(&mut pane, &["n"]);
        pane.insert("why");
        press(&mut pane, &["enter"]);
        serve(&mut pane, vec![in_file("@@ -1,2 +1,3 @@\n new\n a\n+f")]);
        press(&mut pane, &["a", "y"]);

        let sent = pane.take_call();
        assert_eq!(
            sent.first().map(|call| &call.args["note"]),
            Some(&"line 6: why".into())
        );
    }

    #[test]
    fn a_note_typed_while_the_file_moves_keeps_the_line_it_was_opened_on() {
        let mut pane = pane_with(vec![in_file(WHOLE)], false);

        press(&mut pane, &["n"]);
        pane.insert("why");
        let drawn = pane.body();
        serve(&mut pane, vec![in_file("@@ -1,2 +1,3 @@\n new\n a\n+f")]);
        assert_eq!(pane.body(), drawn);
        press(&mut pane, &["enter", "a", "y"]);

        let sent = pane.take_call();
        assert_eq!(
            sent.first().map(|call| &call.args["note"]),
            Some(&"line 6: why".into())
        );
    }

    #[rstest]
    #[case::whole(Some(WHOLE), None, "view  whole file · 2 changes")]
    #[case::hunks(
        None,
        Some("a reply has no file"),
        "view  hunks only: a reply has no file"
    )]
    fn the_head_says_what_is_shown(
        #[case] whole: Option<&str>,
        #[case] unshown: Option<&str>,
        #[case] expected: &str,
    ) {
        let pane = pane_with(
            vec![ProposalRow {
                whole: whole.map(str::to_owned),
                unshown: unshown.map(str::to_owned),
                ..row("ws1", 3, 2)
            }],
            false,
        );

        assert!(pane.head().iter().any(|line| line.text() == expected));
    }

    #[test]
    fn a_change_request_carries_the_written_note() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["c", "enter"]);
        assert_eq!(pane.take_call(), []);
        pane.insert("shorter, please");
        press(&mut pane, &["backspace", "enter"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call(
                "ws1",
                3,
                2,
                &Verdict::Change("shorter, pleas".to_owned())
            )]
        );
        assert_eq!(pane.writing(), false);
    }

    #[test]
    fn a_pending_reply_is_edited_in_place_and_saved_as_a_rewrite() {
        let mut reply = row("ws1", 3, 2);
        reply.kind = "reply".to_owned();
        reply.diff = "@@ o/r#1 a.rs:3 @@\n bob wrote:\n   +1\n+Fixed.\n+Thanks".to_owned();
        let mut pane = pane_with(vec![reply], false);

        press(&mut pane, &["e"]);
        pane.insert("!");
        press(&mut pane, &["enter"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call(
                "ws1",
                3,
                2,
                &Verdict::Rewrite("Fixed.\nThanks!".to_owned())
            )]
        );
    }

    #[test]
    fn a_proposal_sent_back_offers_no_button_and_takes_no_decision() {
        let mut pane = ProposalsPane::new(false);
        let mut back = row("ws1", 1, 1);
        back.status = "changed".to_owned();
        serve(&mut pane, vec![back]);

        press(&mut pane, &["a", "y", "d", "y", "c"]);

        assert_eq!(
            (pane.buttons(), pane.take_call().len(), pane.writing()),
            (Vec::new(), 0, false)
        );
    }

    #[test]
    fn the_buttons_follow_what_can_be_done() {
        let mut pane = ProposalsPane::new(false);
        serve(&mut pane, vec![row("ws1", 1, 1)]);
        let labels = |pane: &ProposalsPane| {
            pane.buttons()
                .iter()
                .map(|button| button.label)
                .collect::<Vec<_>>()
        };
        let offered = labels(&pane);
        press(&mut pane, &["a"]);
        let confirming = labels(&pane);
        press(&mut pane, &["escape", "c"]);
        let noting = labels(&pane);

        assert_eq!(
            (offered, confirming, noting),
            (
                vec![
                    "Approve",
                    "Approve all",
                    "Deny",
                    "Request change",
                    "Note on line",
                    "Edit"
                ],
                vec!["Confirm", "Cancel"],
                vec!["Send", "Cancel"],
            )
        );
    }

    #[test]
    fn a_click_on_a_line_of_the_change_writes_a_note_on_it() {
        let mut pane = ProposalsPane::new(false);
        serve(&mut pane, vec![row("ws1", 1, 1)]);

        pane.note_at(2);
        pane.insert("why?");
        press(&mut pane, &["enter"]);

        let noted = pane.body().get(3).map(ViewLine::text);
        assert_eq!(noted.as_deref(), Some("  note on line 2: why?"));
    }

    #[test]
    fn approve_all_leaves_replies_to_be_approved_one_by_one() {
        let mut reply = row("ws1", 4, 1);
        reply.kind = "reply".to_owned();
        let mut pane = pane_with(vec![row("ws1", 3, 2), reply], false);

        press(&mut pane, &["Y", "y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 3, 2, &Verdict::Approve)]
        );
    }

    #[test]
    fn a_proposal_with_line_notes_is_not_edited() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["j", "j", "n"]);
        pane.insert("shorter");

        press(&mut pane, &["enter", "e", "y"]);

        assert_eq!(pane.take_call(), []);
        assert_eq!(pane.take_edit().is_some(), false);
    }

    #[test]
    fn only_a_reply_can_be_edited() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["e"]);

        assert_eq!(pane.writing(), false);
    }

    #[test]
    fn an_agent_never_decides_and_the_user_is_told_why() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], true);

        press(&mut pane, &["a", "y"]);

        assert_eq!(pane.take_call(), []);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! An agent runs this window: proposals are for the user")
        );
    }

    #[test]
    fn a_note_typed_over_a_revision_stays_text_and_is_sent_only_after_a_second_look() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["c"]);
        pane.insert("shorter");

        serve(&mut pane, vec![row("ws1", 3, 3)]);
        assert_eq!(pane.writing(), true);
        press(&mut pane, &["a", "y", "enter"]);
        assert_eq!(pane.take_call(), []);
        press(&mut pane, &["enter"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call(
                "ws1",
                3,
                3,
                &Verdict::Change("shorter".to_owned())
            )]
        );
    }

    #[rstest]
    #[case::line_moved("@@ -1 +1,3 @@\n new\n a\n+b", "line 3: why")]
    #[case::line_gone("@@ -1 +1,2 @@\n a\n+c", "line 2: why")]
    fn a_line_note_typed_over_a_revision_keeps_its_text(
        #[case] diff: &str,
        #[case] expected: &str,
    ) {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["j", "j", "n"]);
        pane.insert("why");

        let revised = ProposalRow {
            diff: diff.to_owned(),
            ..row("ws1", 3, 3)
        };
        serve(&mut pane, vec![revised]);
        press(&mut pane, &["enter", "enter"]);
        let mut sent = pane.take_call();
        if sent.is_empty() {
            press(&mut pane, &["a", "y"]);
            sent = pane.take_call();
        }

        assert_eq!(
            sent.first().map(|call| &call.args["note"]),
            Some(&expected.into())
        );
    }

    #[test]
    fn an_empty_line_note_whose_line_is_gone_sends_nothing() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["j", "j", "n"]);

        let revised = ProposalRow {
            diff: "@@ -1 +1,2 @@\n a\n+c".to_owned(),
            ..row("ws1", 3, 3)
        };
        serve(&mut pane, vec![revised]);
        press(&mut pane, &["enter", "enter"]);

        assert_eq!(pane.take_call(), []);
    }

    #[test]
    fn line_notes_on_a_refused_decision_are_counted_when_dropped() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["j", "n"]);
        pane.insert("one");
        press(&mut pane, &["enter", "a", "y"]);

        pane.refused(&[("ws1".to_owned(), 3, 2)]);
        serve(&mut pane, vec![row("ws1", 3, 3)]);

        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! A proposal changed or is gone: dropped 1 line note")
        );
    }

    #[test]
    fn line_notes_dropped_by_a_revision_are_counted_and_sent_ones_are_not() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["j", "n"]);
        pane.insert("one");
        press(&mut pane, &["enter"]);
        serve(&mut pane, vec![row("ws1", 3, 3)]);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! A proposal changed or is gone: dropped 1 line note")
        );

        press(&mut pane, &["j", "n"]);
        pane.insert("two");
        press(&mut pane, &["enter", "a", "y"]);
        serve(&mut pane, Vec::new());
        assert!(!texts(&pane).iter().any(|line| line.contains("dropped")));
    }

    #[test]
    fn a_proposal_revised_under_the_cursor_is_never_decided_at_the_old_revision() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        press(&mut pane, &["a"]);
        serve(&mut pane, vec![row("ws1", 3, 3)]);

        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), []);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! Pick a proposal and a choice first")
        );
    }

    #[test]
    fn the_cursor_follows_its_proposal_when_one_above_it_leaves() {
        let mut pane = pane_with(
            vec![row("ws1", 1, 1), row("ws1", 2, 1), row("ws2", 1, 1)],
            false,
        );
        press(&mut pane, &["]", "a"]);
        serve(&mut pane, vec![row("ws1", 2, 1), row("ws2", 1, 1)]);

        press(&mut pane, &["y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 2, 1, &Verdict::Approve)]
        );
    }

    #[test]
    fn one_proposal_shows_with_its_position_folder_and_diff() {
        let mut comment = row("ws1", 3, 2);
        comment.dir = Some("/w/ws1/app".to_owned());
        comment.kind = "comment".to_owned();
        comment.applied = true;
        comment.error = Some("patch does not apply".to_owned());
        let pane = pane_with(vec![comment, row("ws2", 1, 0)], false);

        assert_eq!(
            texts(&pane),
            [
                "README.md1 of 2",
                "ws1#3 · comment · revision 2 · already in the tree",
                "in    /w/ws1/app",
                "why   document it",
                "Could not apply: patch does not apply",
                "",
                "@@ -1 +1,2 @@",
                " a",
                "+b",
                "",
            ]
        );
    }

    #[test]
    fn previous_and_next_move_one_proposal_and_stop_at_the_ends() {
        let mut pane = pane_with(vec![row("ws1", 1, 1), row("ws1", 2, 1)], false);
        let mut seen = Vec::new();

        for name in ["[", "]", "]", "["] {
            press(&mut pane, &[name]);
            seen.push(pane.cursor());
        }

        assert_eq!(seen, [0, 1, 1, 0]);
    }

    #[test]
    fn scrolling_brings_a_diff_line_into_view_and_a_prompt_leaves_it_there() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
        let mut anchors = vec![pane.anchor()];

        press(&mut pane, &["j"]);
        anchors.push(pane.anchor());
        press(&mut pane, &["a"]);
        anchors.push(pane.anchor());

        assert_eq!(anchors, [0, 1, 1]);
    }

    #[rstest]
    #[case::view_at_the_top(3, 2)]
    #[case::view_at_the_end(10, 8)]
    fn up_moves_the_selection_by_one_line(#[case] rows: usize, #[case] down: usize) {
        let mut long = row("ws1", 3, 2);
        long.diff = " a\n".repeat(rows);
        let mut pane = pane_with(vec![long], false);

        press(&mut pane, &vec!["j"; down]);
        let before = pane.anchor();
        press(&mut pane, &["k"]);

        assert_eq!(pane.anchor().saturating_add(1), before);
    }

    #[test]
    fn the_line_being_noted_stays_in_view() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press(&mut pane, &["j", "j"]);
        let line = pane.anchor();
        press(&mut pane, &["n"]);

        assert_eq!(pane.anchor(), line);
    }

    #[test]
    fn a_proposal_sent_back_takes_no_line_note() {
        let mut changed = row("ws1", 3, 2);
        changed.status = "changed".to_owned();
        let mut pane = pane_with(vec![changed], false);

        press(&mut pane, &["j", "n"]);

        assert_eq!(pane.writing(), false);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! Already sent back: wait for the revision")
        );
    }

    #[test]
    fn approve_all_says_how_many_notes_go_with_it() {
        let mut pane = pane_with(vec![row("ws1", 1, 1), row("ws1", 2, 1)], false);

        press(&mut pane, &["j", "n"]);
        pane.insert("why");
        press(&mut pane, &["enter", "]", "Y"]);

        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("approve all 2 of ws1 (#1 #2) with 1 note?")
        );
    }

    #[test]
    fn selecting_a_workspace_moves_to_its_first_pending_proposal_and_counts_them() {
        let mut changed = row("ws2", 1, 1);
        changed.status = "changed".to_owned();
        let rows = vec![row("ws1", 1, 1), changed, row("ws2", 2, 1)];
        let mut pane = pane_with(rows, false);
        press(&mut pane, &["a"]);

        pane.select_workspace("ws2");
        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), []);
        assert_eq!(pane.cursor(), 2);
        assert_eq!([pane.waiting_in("ws1"), pane.waiting_in("ws2")], [1, 1]);
    }

    #[test]
    fn a_workspace_picked_while_a_note_is_open_never_moves_the_cursor_later() {
        let rows = vec![row("ws1", 1, 1), row("ws2", 2, 1)];
        let served = serde_json::to_string(&Proposals { rows: rows.clone() }).unwrap_or_default();
        let mut pane = pane_with(rows, false);
        press(&mut pane, &["c"]);

        pane.select_workspace("ws2");
        let asked = pane.wants_escape();
        press(&mut pane, &["escape"]);
        pane.refresh(&Served(served));

        assert_eq!((asked, pane.cursor()), (true, 0));
    }

    fn approval(ws: &str, id: u64, rev: u64) -> ActionCall {
        proposal_decide_call(ws, id, rev, &Verdict::Approve)
    }

    #[test]
    fn approve_all_takes_the_pending_proposals_of_one_workspace_after_a_confirm() {
        let mut changed = row("ws1", 3, 1);
        changed.status = "changed".to_owned();
        let rows = vec![
            row("ws1", 1, 1),
            row("ws1", 2, 4),
            changed,
            row("ws2", 1, 1),
        ];
        let mut pane = pane_with(rows, false);

        press(&mut pane, &["y", "Y", "escape", "y"]);
        assert_eq!(pane.take_call(), []);
        press(&mut pane, &["Y"]);
        let shown = texts(&pane);
        assert_eq!(
            shown
                .get(shown.len().saturating_sub(3)..)
                .unwrap_or_default(),
            [
                "#1 README.md · docs",
                "#2 README.md · docs",
                "approve all 2 of ws1 (#1 #2)?"
            ]
        );
        press(&mut pane, &["y"]);

        assert_eq!(
            pane.take_call(),
            [approval("ws1", 1, 1), approval("ws1", 2, 4)]
        );
    }

    #[test]
    fn an_approve_all_is_dropped_when_the_cursor_lands_on_another_workspace() {
        let mut pane = pane_with(vec![row("ws1", 1, 1), row("ws2", 1, 1)], false);
        press(&mut pane, &["Y"]);
        serve(&mut pane, vec![row("ws2", 1, 1)]);

        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), []);
    }

    #[test]
    fn approve_all_skips_and_names_what_changed_since_it_was_shown() {
        let mut pane = pane_with(
            vec![row("ws1", 1, 1), row("ws1", 2, 1), row("ws1", 3, 1)],
            false,
        );
        press(&mut pane, &["Y"]);
        serve(
            &mut pane,
            vec![row("ws1", 2, 1), row("ws1", 3, 2), row("ws1", 4, 1)],
        );
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("approve all 3 of ws1 (#1 #2 #3)?")
        );

        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), [approval("ws1", 2, 1)]);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! Skipped #1 #3 of ws1: changed or gone, read again")
        );
    }
}
