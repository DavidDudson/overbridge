//! Proposed changes, decided by approve, deny or a note asking for a change.
//!
//! A confirmed decision is an [`ActionCall`] (`take_call`) the shell posts to obd with the human token, bound to the revision or
//! digest shown: a proposal that changed since is refused, never decided. The shell draws the change and says what of it was read.

use ob_action::Action;
use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{ProposalRow, Proposals, Requests, RuleRow};
use std::collections::{BTreeMap, BTreeSet};

use crate::call::{ActionCall, Verdict, proposal_call, proposal_decide_call};
use crate::fetch::Fetch;
use crate::key::ViewKey;
use crate::lines::{Span, ViewLine, error_line, step};
use crate::proposal_notes::{DiffPlace, LineNotes, change_rows, line_places};
use crate::requests_pane::{PaneButton, RequestScope};
use crate::slot::Slot;

/// The change a decision names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProposalSubject {
    File { ws: String, id: u64, rev: u64 },
    Config { id: String, digest: String },
}

impl ProposalSubject {
    /// The same proposal, whatever its revision.
    fn revises(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File { ws, id, .. }, Self::File { ws: of, id: at, .. }) => ws == of && id == at,
            (Self::Config { id, .. }, Self::Config { id: other, .. }) => id == other,
            (Self::File { .. }, Self::Config { .. }) | (Self::Config { .. }, Self::File { .. }) => {
                false
            }
        }
    }
}

/// The change to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalShown<'pane> {
    pub subject: ProposalSubject,
    pub file: &'pane str,
    /// The whole file with the change in it, else the hunks.
    pub text: &'pane str,
    /// A reply's text, not the file's source.
    pub prose: bool,
    /// `text` is the whole file.
    pub whole: bool,
}

/// What the cursor picks from: every listed file proposal, then every listed change of the root config.
#[derive(Debug, Clone, Copy)]
enum Entry<'model> {
    File(&'model ProposalRow),
    Config(&'model RuleRow),
}

impl<'model> Entry<'model> {
    const fn ws(self) -> &'model str {
        match self {
            Self::File(row) => row.ws.as_str(),
            Self::Config(rule) => rule.ws.as_str(),
        }
    }

    fn waits(self) -> bool {
        match self {
            Self::File(row) => row.status == "pending",
            Self::Config(_) => true,
        }
    }

    fn subject(self) -> ProposalSubject {
        match self {
            Self::File(row) => ProposalSubject::File {
                ws: row.ws.clone(),
                id: row.id,
                rev: row.rev,
            },
            Self::Config(rule) => ProposalSubject::Config {
                id: rule.id.clone(),
                digest: rule.digest.clone(),
            },
        }
    }

    /// What a read of it is kept under, so another change under the same number has to be read again.
    fn mark(self) -> (ProposalSubject, String) {
        let diff = match self {
            Self::File(row) => &row.diff,
            Self::Config(rule) => &rule.diff,
        };

        (self.subject(), diff.clone())
    }
}

/// The choice on a change of the root config, and the change it was picked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PickedConfig {
    id: String,
    digest: String,
    apply: bool,
}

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

/// What the last draw showed.
#[derive(Debug, Default)]
struct Seen {
    /// The drawn cursor is on the pane's line, not on a header.
    on_line: bool,
    /// The change is on screen now, with nothing over it.
    in_view: bool,
    /// The changes whose every changed line was on screen.
    read: BTreeSet<(ProposalSubject, String)>,
}

#[derive(Debug)]
pub struct ProposalsPane {
    slot: Slot<Proposals>,
    /// The view that lists the changes of the root config.
    rules: Slot<Requests>,
    scope: RequestScope,
    /// The cursor still has to go to the first entry that waits.
    unlanded: bool,
    cursor: usize,
    /// The line of the text shown that the cursor is on.
    line: usize,
    picked: Option<Picked>,
    config: Option<PickedConfig>,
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
    /// The text a line note is being typed against.
    frozen: Option<String>,
    seen: Seen,
}

fn entries<'model>(
    files: Option<&'model Proposals>,
    rules: Option<&'model Requests>,
    scope: &'model RequestScope,
) -> impl Iterator<Item = Entry<'model>> {
    let files = files.into_iter().flat_map(|model| &model.rows);
    let rules = rules.into_iter().flat_map(|model| &model.rules);

    files
        .map(Entry::File)
        .chain(rules.map(Entry::Config))
        .filter(move |entry| scope.lists(entry.ws()))
}

impl ProposalsPane {
    /// `under_agent`: an agent runs this process.
    #[must_use]
    pub fn new(under_agent: bool) -> Self {
        Self {
            slot: Slot::new(),
            rules: Slot::new(),
            scope: RequestScope::Every,
            unlanded: false,
            cursor: 0,
            line: 0,
            picked: None,
            config: None,
            all: None,
            noting: None,
            reread: false,
            sent: BTreeSet::new(),
            notes: BTreeMap::new(),
            under_agent,
            calls: Vec::new(),
            edit: None,
            note: None,
            frozen: None,
            seen: Seen::default(),
        }
    }

    #[must_use]
    pub const fn view_key() -> ViewKey {
        ViewKey::Proposals
    }

    /// Returns whether to redraw. The cursor follows its proposal; a choice for one that changed or left is dropped, and a note being written is kept.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.subject();
        let changed = self.slot.refresh(fetch, &Self::view_key());
        self.follow(before.as_ref());

        changed
    }

    /// Takes the changes of the root config from the view that lists them. Returns whether to redraw.
    pub fn refresh_rules(&mut self, fetch: &dyn Fetch) -> bool {
        let before = self.subject();
        let changed = self.rules.refresh(fetch, &ViewKey::Requests);
        self.follow(before.as_ref());

        changed
    }

    fn follow(&mut self, before: Option<&ProposalSubject>) {
        let followed = before.and_then(|held| self.position_of(held));
        self.cursor = followed.unwrap_or_else(|| step(self.cursor, 0, self.len()));
        let opened = before != self.subject().as_ref();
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
        if self
            .config
            .as_ref()
            .is_some_and(|picked| self.rule_of(picked).is_none())
        {
            self.config = None;
        }
        self.keep_listed_reads();
        let dropped = self.drop_unlisted_notes();
        if opened {
            self.open();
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
    }

    fn keep_listed_reads(&mut self) {
        let listed: BTreeSet<(ProposalSubject, String)> =
            entries(self.slot.model(), self.rules.model(), &RequestScope::Every)
                .map(Entry::mark)
                .collect();
        self.seen.read.retain(|mark| listed.contains(mark));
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
            let place = line_places(&frozen).into_iter().nth(at)??;
            Some((at, line, place.name()))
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
                self.line = found;
                self.seen.on_line = true;
                (picked, Some(found), text)
            }
            (None, Some((_, _, name))) if !text.trim().is_empty() => {
                (picked, None, format!("{name}: {text}"))
            }
            (None, _) => (picked, None, text),
        });
    }

    /// Lists only what `scope` holds. A choice or note on a proposal that leaves the list is dropped. True when the
    /// scope changed.
    pub fn show(&mut self, scope: RequestScope) -> bool {
        if self.scope == scope {
            return false;
        }
        let held = self.subject();
        self.scope = scope;
        if let Some(index) = held.as_ref().and_then(|held| self.position_of(held)) {
            self.cursor = index;
        } else {
            self.cursor = 0;
            self.cancel();
            self.noting = None;
            self.frozen = None;
            self.reread = false;
            self.note = None;
            self.open();
            self.unlanded = true;
            self.land();
        }

        true
    }

    /// Picks the first proposal that waits, unless a choice or note is in progress.
    pub fn reland(&mut self) {
        if !self.wants_escape() {
            self.unlanded = true;
            self.land();
        }
    }

    fn land(&mut self) {
        if self.len() == 0 || !std::mem::take(&mut self.unlanded) {
            return;
        }
        let found = self.listed().position(Entry::waits);
        if let Some(index) = found.filter(|index| *index != self.cursor) {
            self.cursor = index;
            self.open();
            self.cancel();
        }
    }

    /// Drops the choice that waits for a confirm.
    fn cancel(&mut self) {
        self.picked = None;
        self.config = None;
        self.all = None;
    }

    fn listed(&self) -> impl Iterator<Item = Entry<'_>> {
        entries(self.slot.model(), self.rules.model(), &self.scope)
    }

    fn len(&self) -> usize {
        self.listed().count()
    }

    fn entry(&self) -> Option<Entry<'_>> {
        self.listed().nth(self.cursor)
    }

    fn subject(&self) -> Option<ProposalSubject> {
        self.entry().map(Entry::subject)
    }

    fn position_of(&self, held: &ProposalSubject) -> Option<usize> {
        self.listed()
            .position(|entry| entry.subject().revises(held))
    }

    /// The names of what waits in `scope`, whatever the pane lists. A new revision keeps its proposal's name.
    #[must_use]
    pub fn pending(&self, scope: &RequestScope) -> BTreeSet<String> {
        entries(self.slot.model(), self.rules.model(), scope)
            .filter(|entry| entry.waits())
            .map(|entry| match entry.subject() {
                ProposalSubject::File { ws, id, .. } => format!("{ws}/{id}"),
                ProposalSubject::Config { id, .. } => id,
            })
            .collect()
    }

    /// What waits in `scope`, whatever the pane lists.
    #[must_use]
    pub fn waiting(&self, scope: &RequestScope) -> usize {
        entries(self.slot.model(), self.rules.model(), scope)
            .filter(|entry| entry.waits())
            .count()
    }

    #[must_use]
    pub const fn wants_escape(&self) -> bool {
        self.picked.is_some()
            || self.config.is_some()
            || self.all.is_some()
            || self.noting.is_some()
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    #[must_use]
    pub fn shown(&self) -> Option<ProposalShown<'_>> {
        let entry = self.entry()?;
        let subject = entry.subject();

        Some(match entry {
            Entry::File(row) => ProposalShown {
                subject,
                file: &row.file,
                text: self.text_of(row),
                prose: row.kind == "reply",
                whole: row.whole.as_deref() == Some(self.text_of(row)),
            },
            Entry::Config(rule) => ProposalShown {
                subject,
                file: CONFIG_FILE,
                text: &rule.diff,
                prose: false,
                whole: false,
            },
        })
    }

    /// The line the cursor is on; none on a header.
    #[must_use]
    pub fn place(&self) -> Option<DiffPlace> {
        let place = line_places(self.text()).get(self.line).copied()?;

        place.filter(|_| self.seen.on_line)
    }

    /// Follows the cursor of the drawn diff. A note being written keeps its line.
    pub fn point(&mut self, place: Option<DiffPlace>) {
        if self.noting.is_some() {
            return;
        }
        let row = place.and_then(|place| self.row_at(place));
        self.seen.on_line = row.is_some();
        self.line = row.unwrap_or(self.line);
    }

    fn row_at(&self, place: DiffPlace) -> Option<usize> {
        line_places(self.text())
            .iter()
            .position(|found| *found == Some(place))
    }

    /// Whether the change shown is on screen now, with nothing over it, which an approval needs.
    pub const fn set_in_view(&mut self, in_view: bool) {
        self.seen.in_view = in_view;
    }

    /// Every changed line of the change shown was on screen, which an approval needs.
    pub fn mark_read(&mut self) {
        let mark = self.entry().map(Entry::mark);
        self.seen.read.extend(mark);
    }

    /// Why the change shown cannot be approved yet.
    fn approval_refusal(&self) -> Option<&'static str> {
        let read = self
            .entry()
            .is_some_and(|entry| self.seen.read.contains(&entry.mark()));

        match (self.seen.in_view, read) {
            (false, _) => Some(NOT_IN_VIEW),
            (true, false) => Some(UNREAD),
            (true, true) => None,
        }
    }

    /// The proposals of an approve-all, as listed now, that were not read.
    fn unread_in(&self, all: &PickedAll) -> Vec<Picked> {
        let unread = |picked: &&Picked| {
            self.row_of(picked)
                .is_some_and(|row| !self.seen.read.contains(&Entry::File(row).mark()))
        };

        all.picks.iter().filter(unread).cloned().collect()
    }

    /// Says why when an approve-all names a change nobody read.
    fn refuse_all(&mut self, all: &PickedAll) -> bool {
        let unread = self.unread_in(all);
        self.note = match (self.seen.in_view, unread.is_empty()) {
            (false, _) => Some(NOT_IN_VIEW.to_owned()),
            (true, false) => Some(format!(
                "Read {} to its last change first",
                numbers(unread.iter())
            )),
            (true, true) => None,
        };

        self.note.is_some()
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
        match self.entry() {
            Some(Entry::File(row)) => self.text_of(row),
            Some(Entry::Config(rule)) => &rule.diff,
            None => "",
        }
    }

    /// Puts the cursor on the first change of a whole file, else at the top.
    fn open(&mut self) {
        self.seen.on_line = true;
        self.line = self
            .row()
            .filter(|row| row.whole.is_some())
            .and_then(|row| change_rows(self.text_of(row)).first().copied())
            .unwrap_or_default();
    }

    fn step_change(&mut self, forward: bool) {
        let rows = change_rows(self.text());
        let next = if forward {
            rows.into_iter().find(|row| *row > self.line)
        } else {
            rows.into_iter().rev().find(|row| *row < self.line)
        };
        self.note = None;
        self.seen.on_line |= next.is_some();
        self.line = next.unwrap_or(self.line);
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
        match self.entry()? {
            Entry::File(row) => Some(row),
            Entry::Config(_) => None,
        }
    }

    fn rule(&self) -> Option<&RuleRow> {
        match self.entry()? {
            Entry::File(_) => None,
            Entry::Config(rule) => Some(rule),
        }
    }

    /// Still listed with the digest the user saw.
    fn rule_of(&self, picked: &PickedConfig) -> Option<&RuleRow> {
        self.rules
            .model()?
            .rules
            .iter()
            .find(|rule| rule.id == picked.id && rule.digest == picked.digest)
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
        self.cursor = step(self.cursor, delta, self.len());
        self.open();
        self.note = None;
        self.cancel();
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
        self.cancel();
        if self.sent_back() {
            return;
        }
        let refusal = applies(&verdict).then(|| self.approval_refusal()).flatten();
        if let Some(why) = refusal {
            self.note = Some(why.to_owned());
        } else {
            self.picked = self.pick(verdict);
        }
    }

    fn choose_config(&mut self, apply: bool) {
        self.note = None;
        self.cancel();
        let Some(rule) = self.rule() else {
            return;
        };
        let picked = PickedConfig {
            id: rule.id.clone(),
            digest: rule.digest.clone(),
            apply,
        };
        match self.refused_config(rule, apply) {
            Some(why) => self.note = Some(why.to_owned()),
            None => self.config = Some(picked),
        }
    }

    fn refused_config(&self, rule: &RuleRow, apply: bool) -> Option<&'static str> {
        match (apply, rule.blocked.is_some()) {
            (true, true) => Some(BLOCKED),
            (true, false) => self.approval_refusal(),
            (false, _) => None,
        }
    }

    fn approve(&mut self) {
        if self.rule().is_some() {
            self.choose_config(true);
        } else {
            self.choose(Verdict::Approve);
        }
    }

    fn deny(&mut self) {
        if self.rule().is_some() {
            self.choose_config(false);
        } else {
            self.choose(Verdict::Deny);
        }
    }

    fn choose_all(&mut self) {
        self.note = None;
        self.cancel();
        let Some(all) = self.pick_all() else {
            return;
        };
        if !self.refuse_all(&all) {
            self.all = Some(all);
        }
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
        self.cancel();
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
        let at = self.line;
        if self.place().is_none() {
            self.note = Some("Move to a line of the change first".to_owned());
            return;
        }
        let text = self
            .line_notes()
            .and_then(|notes| notes.get(at))
            .unwrap_or_default()
            .to_owned();
        self.note = None;
        self.cancel();
        self.frozen = Some(self.text().to_owned());
        self.noting = self
            .pick(Verdict::Change(String::new()))
            .map(|picked| (picked, Some(at), text));
    }

    fn discard_line_note(&mut self) {
        let Some(row) = self.row().filter(|_| self.seen.on_line) else {
            return;
        };
        let key = (row.ws.clone(), row.id, row.rev);
        if let Some(notes) = self.notes.get_mut(&key) {
            notes.discard(self.line);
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
        self.cancel();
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
            if !self.refuse_all(&all) {
                self.send_all(&all);
            }
            return;
        }
        if let Some(picked) = self.config.take() {
            self.send_config(&picked);
            return;
        }
        let Some(picked) = self.picked.take() else {
            self.note = Some("Pick a proposal and a choice first".to_owned());
            return;
        };
        let refusal = applies(&picked.verdict)
            .then(|| self.approval_refusal())
            .flatten();
        if let Some(why) = refusal {
            self.note = Some(why.to_owned());
        } else {
            self.send(&picked);
        }
    }

    fn send_config(&mut self, picked: &PickedConfig) {
        let refusal = match self.rule_of(picked) {
            _ if self.under_agent => Some(UNDER_AGENT),
            None => Some(STALE),
            Some(rule) => self.refused_config(rule, picked.apply),
        };
        self.note = refusal.map(str::to_owned);
        if refusal.is_none() {
            let action = if picked.apply {
                Action::ProposalApply
            } else {
                Action::ProposalReject
            };
            self.calls
                .push(proposal_call(action, &picked.id, &picked.digest));
        }
    }

    fn send(&mut self, picked: &Picked) {
        if self.under_agent {
            self.note = Some(UNDER_AGENT.to_owned());
        } else if !self.current(picked) {
            self.note = Some(STALE.to_owned());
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

    /// All of it but the change: [`Self::head`], then [`Self::foot`].
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        [self.head(), self.foot()].concat()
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
        if let Some(rule) = self.rule() {
            return config_buttons(rule, self.config.as_ref());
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

    /// Writes a note on a line of the change.
    pub fn note_at(&mut self, place: DiffPlace) {
        if self.noting.is_some() || self.row().is_none_or(|row| row.status != "pending") {
            return;
        }
        if self.row_at(place).is_some() {
            self.point(Some(place));
            self.start_line_note();
        }
    }

    /// Which proposal this is, to keep above the change.
    #[must_use]
    pub fn head(&self) -> Vec<ViewLine> {
        let failed = [self.slot.error(), self.rules.error()];
        let mut out: Vec<ViewLine> = failed.into_iter().flatten().map(error_line).collect();
        let total = self.len();
        match self.entry() {
            Some(Entry::File(row)) => out.extend(header(row, self.cursor, total)),
            Some(Entry::Config(rule)) => out.extend(config_header(rule, self.cursor, total)),
            None if self.slot.model().is_some() => {
                out.push(ViewLine::plain("No pending proposals", Token::InkMuted));
            }
            None if out.is_empty() => {
                out.push(ViewLine::plain("Loading proposals…", Token::InkMuted));
            }
            None => {}
        }

        out
    }

    /// The notes kept on its lines and what is being asked, to keep below the change.
    #[must_use]
    pub fn foot(&self) -> Vec<ViewLine> {
        let mut out = Vec::new();
        if self.entry().is_some() {
            let kept = self.line_notes().map_or_else(Vec::new, LineNotes::named);
            out.extend(
                kept.into_iter()
                    .map(|note| ViewLine::plain(format!("note on {note}"), Token::InkBright)),
            );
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

    fn noted_in(&self, all: &PickedAll) -> usize {
        all.picks
            .iter()
            .filter_map(|picked| self.notes.get(&(picked.ws.clone(), picked.id, picked.rev)))
            .map(LineNotes::len)
            .sum()
    }

    fn prompt(&self) -> String {
        let noted = with_notes(self.line_notes().map_or(0, LineNotes::len));
        if let Some((_picked, Some(row), text)) = &self.noting {
            let place = line_places(self.text()).get(*row).copied().flatten();
            let name = place.map_or_else(|| "the line".to_owned(), DiffPlace::name);

            format!("your note on {name}: {text}")
        } else if let Some((picked, None, text)) = &self.noting {
            if matches!(picked.verdict, Verdict::Rewrite(_)) {
                format!("reply: {text}")
            } else {
                format!("change: {text}{noted}")
            }
        } else if let Some(all) = &self.all {
            all_prompt(all, self.noted_in(all))
        } else if let Some(picked) = &self.config {
            config_prompt(picked.apply).to_owned()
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

    out
}

fn config_header(rule: &RuleRow, index: usize, total: usize) -> Vec<ViewLine> {
    let muted = |text: String| ViewLine::plain(text, Token::InkMuted);
    let position = ViewLine {
        spans: vec![
            Span::new(CONFIG_FILE, Token::InkBright),
            Span::new(
                format!("{} of {total}", index.saturating_add(1)),
                Token::InkMuted,
            ),
        ],
        selected: false,
    };
    let blocked = rule
        .blocked
        .iter()
        .map(|why| ViewLine::plain(why.clone(), Token::StatusAttention));
    let reason = rule.why.lines().map(|line| muted(format!("  {line}")));

    [
        position,
        muted(format!("{} · root config change · {}", rule.ws, rule.id)),
    ]
    .into_iter()
    .chain(blocked)
    .chain([muted(
        "reason (written by the agent, not verified):".to_owned(),
    )])
    .chain(reason)
    .collect()
}

fn config_buttons(rule: &RuleRow, picked: Option<&PickedConfig>) -> Vec<PaneButton> {
    let button = |label, key| PaneButton { label, key };

    match picked {
        Some(picked) if picked.apply => vec![button("Apply", "y"), button("Cancel", "escape")],
        Some(_) => vec![button("Reject", "y"), button("Cancel", "escape")],
        None if rule.blocked.is_some() => vec![button("Reject", "d")],
        None => vec![button("Apply", "a"), button("Reject", "d")],
    }
}

const fn config_prompt(apply: bool) -> &'static str {
    if apply {
        "Write this change to the root config.yml?"
    } else {
        "Reject this proposal?"
    }
}

/// Whether the verdict writes the change to the tree.
const fn applies(verdict: &Verdict) -> bool {
    match verdict {
        Verdict::Approve | Verdict::Edit => true,
        Verdict::Deny | Verdict::Change(_) | Verdict::Rewrite(_) => false,
    }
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

const CONFIG_FILE: &str = "config.yml";

const CONFIG_ONLY: &str = "A change of the root config is only applied or rejected";

const BLOCKED: &str = "This change cannot be applied: reject it";

const NOT_IN_VIEW: &str = "The change is not in view: look at it, then approve (deny still works)";

const UNREAD: &str = "Read the change to its last changed line, then approve (deny still works)";

const STALE: &str = "The proposal changed or is gone: read it again";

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
        if self.rule().is_some() && matches!(name.as_str(), "c" | "n" | "x" | "e" | "Y") {
            self.note = Some(CONFIG_ONLY.to_owned());
            return KeyOutcome::Consumed;
        }
        match name.as_str() {
            "]" => self.move_cursor(1),
            "[" => self.move_cursor(-1),
            "a" => self.approve(),
            "Y" => self.choose_all(),
            "d" => self.deny(),
            "c" => self.start_note(),
            "n" => self.start_line_note(),
            "J" => self.step_change(true),
            "K" => self.step_change(false),
            "x" => self.discard_line_note(),
            "e" => self.edit_row(),
            "y" => self.confirm(),
            "escape" => {
                self.note = None;
                self.cancel();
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
        read_all(pane);
    }

    fn read_all(pane: &mut ProposalsPane) {
        pane.set_in_view(true);
        let marks: Vec<_> = pane.listed().map(Entry::mark).collect();
        pane.seen.read.extend(marks);
    }

    fn on_line(no: usize) -> DiffPlace {
        DiffPlace { old: false, no }
    }

    fn press_on(pane: &mut ProposalsPane, line: usize, name: &str) {
        pane.point(Some(on_line(line)));
        press(pane, &[name]);
    }

    fn pane_with(rows: Vec<ProposalRow>, under_agent: bool) -> ProposalsPane {
        let mut pane = ProposalsPane::new(under_agent);
        serve(&mut pane, rows);
        pane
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

        press_on(&mut pane, 2, "n");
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

        press_on(&mut pane, 1, "n");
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

        press_on(&mut pane, 1, "n");
        pane.insert("gone");
        press(&mut pane, &["enter", "x"]);
        press_on(&mut pane, 2, "n");
        pane.insert("never kept");
        press(&mut pane, &["escape", "a", "y"]);

        assert_eq!(
            pane.take_call(),
            [proposal_decide_call("ws1", 3, 2, &Verdict::Approve)]
        );
    }

    #[test]
    fn a_kept_note_is_shown_with_its_line_until_the_proposal_is_revised() {
        let mut pane = pane_with(vec![row("ws1", 3, 2)], false);

        press_on(&mut pane, 2, "n");
        pane.insert("why");
        press(&mut pane, &["enter"]);
        let shown = texts(&pane);
        serve(&mut pane, vec![row("ws1", 3, 3)]);

        assert_eq!(
            shown.last().map(String::as_str),
            Some("note on line 2: why")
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

    #[test]
    fn a_whole_file_opens_on_its_first_change_and_steps_between_them() {
        let mut pane = pane_with(vec![in_file(WHOLE)], false);

        let opened = pane.place();
        press(&mut pane, &["J"]);
        let next = pane.place();
        press(&mut pane, &["J"]);
        let last = pane.place();
        press(&mut pane, &["K"]);

        let removed = Some(DiffPlace { old: true, no: 7 });
        assert_eq!(
            [opened, next, last, pane.place()],
            [Some(on_line(6)), removed, removed, Some(on_line(6))]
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
        serve(&mut pane, vec![in_file("@@ -1,2 +1,3 @@\n new\n a\n+f")]);
        assert_eq!(pane.shown().map(|shown| shown.text), Some(WHOLE));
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

        pane.note_at(on_line(9));
        assert_eq!(pane.writing(), false);
        pane.note_at(on_line(2));
        pane.insert("why?");
        press(&mut pane, &["enter"]);

        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("note on line 2: why?")
        );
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
        press_on(&mut pane, 2, "n");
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
        press_on(&mut pane, 2, "n");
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
        press_on(&mut pane, 2, "n");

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
        press_on(&mut pane, 1, "n");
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
        press_on(&mut pane, 1, "n");
        pane.insert("one");
        press(&mut pane, &["enter"]);
        serve(&mut pane, vec![row("ws1", 3, 3)]);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! A proposal changed or is gone: dropped 1 line note")
        );

        press_on(&mut pane, 1, "n");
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
            ]
        );
        assert_eq!(
            pane.shown(),
            Some(ProposalShown {
                subject: ProposalSubject::File {
                    ws: "ws1".to_owned(),
                    id: 3,
                    rev: 2
                },
                file: "README.md",
                text: "@@ -1 +1,2 @@\n a\n+b",
                prose: false,
                whole: false,
            })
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
    fn a_proposal_sent_back_takes_no_line_note() {
        let mut changed = row("ws1", 3, 2);
        changed.status = "changed".to_owned();
        let mut pane = pane_with(vec![changed], false);

        press_on(&mut pane, 1, "n");

        assert_eq!(pane.writing(), false);
        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("! Already sent back: wait for the revision")
        );
    }

    #[test]
    fn approve_all_says_how_many_notes_go_with_it() {
        let mut pane = pane_with(vec![row("ws1", 1, 1), row("ws1", 2, 1)], false);

        press_on(&mut pane, 1, "n");
        pane.insert("why");
        press(&mut pane, &["enter", "]", "Y"]);

        assert_eq!(
            texts(&pane).last().map(String::as_str),
            Some("approve all 2 of ws1 (#1 #2) with 1 note?")
        );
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

    fn own(ws: &str) -> RequestScope {
        RequestScope::Workspace(ws.to_owned())
    }

    #[test]
    fn a_scope_lists_its_own_lands_on_what_waits_and_drops_a_choice_made_elsewhere() {
        let mut changed = row("ws2", 1, 1);
        changed.status = "changed".to_owned();
        let rows = vec![row("ws1", 1, 1), changed, row("ws2", 2, 1)];
        let mut pane = pane_with(rows, false);
        press(&mut pane, &["a"]);

        assert!(pane.show(own("ws2")));
        press(&mut pane, &["y"]);

        assert_eq!(pane.take_call(), []);
        assert_eq!(
            texts(&pane).first().map(String::as_str),
            Some("README.md2 of 2")
        );
        assert_eq!(
            [
                pane.waiting(&own("ws1")),
                pane.waiting(&own("ws2")),
                pane.waiting(&RequestScope::Outside(["ws1".to_owned()].into()))
            ],
            [1, 1, 1]
        );
        pane.show(own("ws3"));
        assert_eq!(
            texts(&pane).first().map(String::as_str),
            Some("No pending proposals")
        );
    }

    #[rstest]
    #[case::covered(
        false,
        true,
        "! The change is not in view: look at it, then approve (deny still works)"
    )]
    #[case::cut(
        true,
        false,
        "! Read the change to its last changed line, then approve (deny still works)"
    )]
    fn only_a_change_in_view_and_read_is_approved(
        #[case] in_view: bool,
        #[case] read: bool,
        #[case] why: &str,
    ) {
        for keys in [["a", "y"], ["e", "y"]] {
            let mut pane = pane_with(vec![row("ws1", 3, 2)], false);
            // Picked while it could be, so the confirm has to look again.
            press(&mut pane, &keys[..1]);
            pane.set_in_view(in_view);
            if !read {
                pane.seen.read.clear();
            }

            press(&mut pane, &keys[1..]);
            let confirmed = texts(&pane).last().cloned();
            press(&mut pane, &keys);
            let sent = pane.take_call();
            press(&mut pane, &["d", "y"]);

            assert_eq!((confirmed.as_deref(), sent), (Some(why), Vec::new()));
            assert_eq!(
                pane.take_call(),
                [proposal_decide_call("ws1", 3, 2, &Verdict::Deny)]
            );
        }
    }

    #[test]
    fn approve_all_names_what_was_not_read() {
        let mut pane = ProposalsPane::new(false);
        let rows = vec![row("ws1", 1, 1), row("ws1", 2, 1)];
        pane.refresh(&Served(
            serde_json::to_string(&Proposals { rows }).unwrap_or_default(),
        ));
        pane.set_in_view(true);
        pane.mark_read();

        press(&mut pane, &["Y", "y"]);
        let refused = pane.take_call();
        let shown = texts(&pane);
        press(&mut pane, &["]", "Y"]);
        let named = texts(&pane).last().cloned();
        pane.mark_read();
        press(&mut pane, &["Y", "y"]);

        assert_eq!(refused, []);
        assert_eq!(
            shown.last().map(String::as_str),
            Some("! Pick a proposal and a choice first")
        );
        assert_eq!(named.as_deref(), Some("! Read #2 to its last change first"));
        assert_eq!(
            pane.take_call(),
            [approval("ws1", 1, 1), approval("ws1", 2, 1)]
        );
    }

    fn config_pane(digest: &str, blocked: Option<&str>, under_agent: bool) -> ProposalsPane {
        let mut pane = pane_with(Vec::new(), under_agent);
        serve_config(&mut pane, digest, blocked);
        pane
    }

    fn serve_config(pane: &mut ProposalsPane, digest: &str, blocked: Option<&str>) {
        let body = serde_json::to_string(&Requests {
            rows: Vec::new(),
            decided: Vec::new(),
            rules: vec![RuleRow {
                id: "0123456789abcdef".to_owned(),
                ws: "ws9".to_owned(),
                why: "allow docs reads".to_owned(),
                created_at: 0,
                diff: "@@ -1 +1,2 @@\n read-paths:\n+  - /srv/more".to_owned(),
                digest: digest.to_owned(),
                blocked: blocked.map(str::to_owned),
            }],
        })
        .unwrap_or_default();
        pane.refresh_rules(&Served(body));
        read_all(pane);
    }

    #[rstest]
    #[case::apply(["a", "y"], Action::ProposalApply)]
    #[case::reject(["d", "y"], Action::ProposalReject)]
    fn a_config_change_is_decided_with_the_digest_shown(
        #[case] keys: [&str; 2],
        #[case] action: Action,
    ) {
        let mut pane = config_pane("r1", None, false);
        let shown = texts(&pane);
        press(&mut pane, &keys);

        assert_eq!(
            shown,
            [
                "config.yml1 of 1",
                "ws9 · root config change · 0123456789abcdef",
                "reason (written by the agent, not verified):",
                "  allow docs reads",
            ]
        );
        assert_eq!(
            pane.take_call(),
            [proposal_call(action, "0123456789abcdef", "r1")]
        );
    }

    #[test]
    fn a_config_change_that_moved_on_is_blocked_or_was_not_read_is_never_applied() {
        let mut moved = config_pane("r1", None, false);
        press(&mut moved, &["a"]);
        serve_config(&mut moved, "r2", None);
        press(&mut moved, &["y"]);
        let mut blocked = config_pane("r1", Some("read-only"), false);
        press(&mut blocked, &["a", "y"]);
        let mut unread = config_pane("r1", None, false);
        unread.seen.read.clear();
        press(&mut unread, &["a", "y"]);
        let mut agent = config_pane("r1", None, true);
        press(&mut agent, &["a", "y"]);

        assert_eq!(
            [&mut moved, &mut blocked, &mut unread, &mut agent].map(ProposalsPane::take_call),
            [Vec::new(), Vec::new(), Vec::new(), Vec::new()]
        );
        assert_eq!(
            blocked.buttons(),
            [PaneButton {
                label: "Reject",
                key: "d"
            }]
        );
    }
}
