//! Viewport and cursor over an `ob-diffview` layout.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::{Range, RangeInclusive};

use ob_action::HunkIndex;
use ob_diff::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};
use ob_diffview::Highlight;
use ob_diffview::{
    Extras, Folds, HunkId, Layout, Mode, Row, Seen, Shown, ThreadSpot, Viewed, line_of, line_spans,
    merge_spans,
};
use ob_proto::gui::{ItemNote, ItemStatus};

use crate::anchor::{self, Anchor, anchor_of, hunk_of};
use crate::code_ref::{CodeRef, Missed};
use crate::comments::{Comment, Comments, Side};
use crate::copy::rows_text;
use crate::edited::{Spot, edited_line, remembered};
use crate::findings::Findings;
use crate::focus::{
    Choices, FileFocus, Opened, first_in, hidden, hides_change, reason_in, reasons, routine,
    safe_to_skip, shown, unpadded, verdicts, why_hidden,
};
use crate::fold::{Own, pad, places};
use crate::items::item_label;
use crate::list::{ListRow, RepoSection, list_rows, repo_of};
use crate::marks::{Mark, gutter, minimap};
use crate::patch::{self, PatchRefusal};
use crate::prefs::{DiffPrefs, Signatures};
use crate::risks::Risks;
use crate::threads::{Placed, Thread, Threads, toggle_key};
use crate::viewing::Viewing;
use crate::wrap::{Columns, finding_text, line_count, risk_text, why_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Down(usize),
    Up(usize),
}

/// A repo's name and, on a review, its PR number.
type RepoKey = (String, Option<u64>);

fn repo_key(repos: &[RepoSection], file: usize) -> RepoKey {
    repo_of(repos, file).map_or_else(Default::default, |repo| {
        let number = repo.head.as_ref().map(|head| head.number);
        (repo.name.clone(), number)
    })
}

fn body_of(hunk: &Hunk) -> String {
    hunk.lines
        .iter()
        .flat_map(|line| {
            let sign = match line.kind {
                LineKind::Added => "+",
                LineKind::Removed => "-",
                LineKind::Context => " ",
            };
            [sign, line.text.as_str(), "\n"]
        })
        .collect()
}

/// Where the cursor is, by what outlives a new read.
struct Place {
    repo: RepoKey,
    path: String,
    on: On,
    /// Rows from the top of the window.
    offset: usize,
}

enum On {
    File,
    Hidden,
    Hunk(String, usize),
    Line(LineKind, String, usize),
    Thread(String, usize),
    Item(String, u32),
    /// The note and which of its rows.
    Note(usize, usize),
    Risk(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrLines {
    /// The PR, as `owner/repo#number` or the name its section has.
    pub repo: String,
    pub path: String,
    pub line: u64,
    pub start: Option<u64>,
    /// The first line is on the removed side.
    pub start_left: bool,
    pub left: bool,
}

#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each view setting is independent, on or off"
)]
pub struct DiffState {
    /// As drawn: a file focused by function has its hunks padded with unchanged lines.
    files: Vec<FileDiff>,
    /// As the diff reads; patches are built from these.
    source: Vec<FileDiff>,
    padded: Vec<Option<Own>>,
    opened_lines: Opened,
    mode: Mode,
    folds: Folds,
    /// In file order; a file without one is drawn whole.
    focus: Vec<Option<FileFocus>>,
    mask: Vec<Shown>,
    opened: BTreeSet<(String, usize)>,
    churn_files: Vec<usize>,
    churn_hunks: BTreeSet<HunkId>,
    everything: bool,
    relaxed: bool,
    layout: Layout,
    top: usize,
    cursor: usize,
    /// The selection runs from it to the cursor.
    mark: Option<usize>,
    /// The rows [`Self::show_code`] highlighted, shown while the cursor stays on the first.
    shown: Option<(usize, usize)>,
    comments: Comments,
    /// What [`Self::comment_rows`] answers, placed anew when the layout, a comment or a repo name changes.
    comment_rows: Vec<(usize, usize)>,
    repos: Vec<RepoSection>,
    findings: Findings,
    threads: Threads,
    toggled_threads: HashSet<String>,
    threads_hidden: bool,
    item_names: bool,
    signatures: Signatures,
    highlight: Highlight,
    matters: bool,
    risks: Risks,
    /// `None` until the renderer has measured itself: no row wraps.
    columns: Option<Columns>,
    /// Per file, the line its last change landed on.
    edited: BTreeMap<(RepoKey, String), Spot>,
    viewing: Viewing,
    /// Viewed hunks are left out, not folded.
    since_view: bool,
}

impl DiffState {
    #[must_use]
    pub fn new(files: Vec<FileDiff>, mode: Mode) -> Self {
        let folds = Folds::new();
        let layout = Layout::build(&files, mode, &folds);
        Self {
            source: files.clone(),
            padded: Vec::new(),
            opened_lines: Opened::new(),
            files,
            mode,
            folds,
            focus: Vec::new(),
            mask: Vec::new(),
            opened: BTreeSet::new(),
            churn_files: Vec::new(),
            churn_hunks: BTreeSet::new(),
            everything: false,
            relaxed: false,
            layout,
            top: 0,
            cursor: 0,
            mark: None,
            shown: None,
            comments: Comments::default(),
            comment_rows: Vec::new(),
            repos: Vec::new(),
            findings: Findings::default(),
            threads: Threads::default(),
            toggled_threads: HashSet::new(),
            threads_hidden: false,
            matters: false,
            item_names: false,
            signatures: Signatures::default(),
            highlight: Highlight::default(),
            risks: Risks::default(),
            columns: None,
            edited: BTreeMap::new(),
            viewing: Viewing::default(),
            since_view: false,
        }
    }

    /// Over another diff, laid out as this one.
    #[must_use]
    pub fn replaced(&self, files: Vec<FileDiff>, focus: Vec<Option<FileFocus>>) -> Self {
        self.reloaded(files, focus, self.repos.clone(), 1)
    }

    /// [`Self::replaced`] with the new diff's repo sections. A file is matched by repo and path, a fold by what its
    /// hunk says, and the cursor keeps its line and its distance from the top of `height` rows.
    #[must_use]
    pub fn reloaded(
        &self,
        files: Vec<FileDiff>,
        focus: Vec<Option<FileFocus>>,
        repos: Vec<RepoSection>,
        height: usize,
    ) -> Self {
        let place = self.place();
        let mut next = Self::new(files, self.mode);
        next.everything = self.everything;
        next.relaxed = self.relaxed;
        next.opened.clone_from(&self.opened);
        next.opened_lines.clone_from(&self.opened_lines);
        next.comments.clone_from(&self.comments);
        next.repos = repos;
        next.threads.clone_from(&self.threads);
        next.threads_hidden = self.threads_hidden;
        next.item_names = self.item_names;
        next.signatures = self.signatures;
        next.highlight = self.highlight;
        next.matters = self.matters;
        next.columns = self.columns;
        next.since_view = self.since_view;
        next.viewing = Viewing::carrying(self.opened_viewed());
        next.toggled_threads.clone_from(&self.toggled_threads);
        next.set_findings(self.findings.clone(), 1);
        next.set_risks(self.risks.clone(), 1);
        next.set_focus(focus, 1);
        next.folds = self.folds_in(&next);
        next.edited = self.edits_in(&next);
        next.relayout(1);
        next.top = next.top.min(next.max_top(height.max(1)));
        if let Some(place) = place {
            next.restore(place, height.max(1));
        }
        next
    }

    fn folds_in(&self, next: &Self) -> Folds {
        let held: HashSet<(RepoKey, &str, String)> = self
            .folds
            .iter()
            .filter_map(|id| {
                let file = self.source.get(id.file)?;
                let body = body_of(file.hunks.get(id.hunk)?);
                Some((repo_key(&self.repos, id.file), file.path.as_str(), body))
            })
            .collect();
        next.source
            .iter()
            .enumerate()
            .flat_map(|(at, file)| {
                let wanted = &held;
                file.hunks
                    .iter()
                    .enumerate()
                    .filter_map(move |(hunk, found)| {
                        let key = (
                            repo_key(&next.repos, at),
                            file.path.as_str(),
                            body_of(found),
                        );
                        wanted.contains(&key).then_some(HunkId { file: at, hunk })
                    })
            })
            .collect()
    }

    /// A file that reads as before keeps its line.
    fn edits_in(&self, next: &Self) -> BTreeMap<(RepoKey, String), Spot> {
        let held: BTreeMap<(RepoKey, &str), &FileDiff> = self
            .source
            .iter()
            .enumerate()
            .map(|(at, file)| ((repo_key(&self.repos, at), file.path.as_str()), file))
            .collect();
        next.source
            .iter()
            .enumerate()
            .filter_map(|(at, file)| {
                let repo = repo_key(&next.repos, at);
                let old = held.get(&(repo.clone(), file.path.as_str())).copied();
                let key = (repo, file.path.clone());
                let line = remembered(old, file, self.edited.get(&key).copied());
                line.map(|line| (key, line))
            })
            .collect()
    }

    /// Takes every change of the diff as new, such as another turn's.
    pub fn restart_edits(&mut self) {
        self.edited = self
            .source
            .iter()
            .enumerate()
            .filter_map(|(at, file)| {
                let key = (repo_key(&self.repos, at), file.path.clone());
                edited_line(None, file).map(|line| (key, line))
            })
            .collect();
    }

    /// For a diff that replaced the last one without an edit, such as another scope's.
    pub fn forget_edits(&mut self) {
        self.edited.clear();
    }

    /// Unfolds the file and shows what focus skipped in it.
    fn uncover(&mut self, file: usize, height: usize) {
        self.folds.retain(|fold| fold.file != file);
        if !self.is_open(file) {
            self.set_open(file, true, height);
        }
        self.relayout(height);
    }

    /// The line the file's last change landed on, a third of the way down; its header when none is known.
    pub fn goto_edit(&mut self, file: usize, height: usize) -> bool {
        if !self.open_file(file, height) {
            return false;
        }
        let found = self.files.get(file).and_then(|shown| {
            let key = (repo_key(&self.repos, file), shown.path.clone());
            let &(kind, no) = self.edited.get(&key)?;
            let hunk = shown.hunks.iter().position(|hunk| {
                hunk.lines
                    .iter()
                    .any(|line| line.kind == kind && line.no == no)
            })?;
            Some((HunkId { file, hunk }, kind, no))
        });
        if let Some((id, kind, no)) = found {
            let old = kind == LineKind::Removed;
            let drawn = self
                .layout
                .window(0, self.layout.len())
                .iter()
                .any(|row| self.row_line(row, old) == Some((id, no, kind)));
            if !drawn {
                self.uncover(file, height);
            }
            self.goto_line_of(id, no, kind, height);
            let above = self.cursor.saturating_sub(height / 3);
            self.top = above.min(self.max_top(height.max(1)));
            self.reveal(height);
        }
        true
    }

    fn place(&self) -> Option<Place> {
        let row = self.layout.row(self.cursor)?;
        let file = self.current_file()?;
        let on = match (row, anchor_of(row)) {
            (Row::Hidden { .. } | Row::Why { .. }, _) => On::Hidden,
            (Row::Thread { thread, part, .. }, _) => {
                On::Thread(self.threads.get(*thread)?.id.clone(), *part)
            }
            (_, Anchor::Line(id, line)) => {
                let line = line_of(&self.files, id, line)?;
                On::Line(line.kind, line.text.clone(), line.no)
            }
            (_, Anchor::Hunk(id)) => {
                let hunk = self.files.get(id.file)?.hunks.get(id.hunk)?;
                On::Hunk(body_of(hunk), hunk.lines.first().map_or(0, |line| line.no))
            }
            (Row::Item { file, item }, _) => {
                let found = self.item(*file, *item)?;
                On::Item(found.name.clone(), found.start)
            }
            (_, Anchor::Note(_, note, part)) => On::Note(note, part),
            (_, Anchor::Risk(_, risk)) => On::Risk(risk),
            _ => On::File,
        };
        Some(Place {
            repo: repo_key(&self.repos, file),
            path: self.files.get(file)?.path.clone(),
            on,
            offset: self.cursor.saturating_sub(self.top),
        })
    }

    fn restore(&mut self, place: Place, height: usize) {
        let found = self.files.iter().enumerate().position(|(at, file)| {
            file.path == place.path && repo_key(&self.repos, at) == place.repo
        });
        let Some(file) = found else {
            return;
        };
        match place.on {
            On::Hidden if self.goto_hidden(file, height) => {}
            On::Thread(id, part) => {
                self.cursor = self.layout.file_row(file).unwrap_or(self.cursor);
                self.follow_thread(&id, part, height);
            }
            on @ (On::File
            | On::Hidden
            | On::Hunk(..)
            | On::Line(..)
            | On::Item(..)
            | On::Note(..)
            | On::Risk(_)) => {
                let rows = self.layout.window(0, self.layout.len());
                let row = self
                    .anchor_in(file, &on)
                    .and_then(|anchor| anchor::find(rows, anchor))
                    .or_else(|| self.layout.file_row(file));
                self.cursor = row.unwrap_or(self.cursor);
            }
        }
        self.top = self
            .cursor
            .saturating_sub(place.offset)
            .min(self.max_top(height));
        self.reveal(height);
    }

    /// The same line or hunk where it is still there, else the one nearest its number.
    fn anchor_in(&self, file: usize, on: &On) -> Option<Anchor> {
        let hunks = self.files.get(file)?.hunks.iter().enumerate();
        match on {
            On::Line(kind, text, no) => hunks
                .flat_map(|(hunk, found)| {
                    let id = HunkId { file, hunk };
                    let lines = found.lines.iter().enumerate();
                    lines.map(move |(at, line)| (id, at, line))
                })
                .min_by_key(|(_, _, line)| {
                    let same = line.kind == *kind && line.text == *text;
                    (!same, line.no.abs_diff(*no))
                })
                .map(|(id, line, _)| Anchor::Line(id, line)),
            On::Hunk(body, no) => hunks
                .min_by_key(|(_, found)| {
                    let first = found.lines.first().map_or(0, |line| line.no);
                    (body_of(found) != *body, first.abs_diff(*no))
                })
                .map(|(hunk, _)| Anchor::Hunk(HunkId { file, hunk })),
            On::Item(name, start) => (0..)
                .map_while(|item| Some((item, self.item(file, item)?)))
                .filter(|(_, found)| found.name == *name)
                .min_by_key(|(_, found)| found.start.abs_diff(*start))
                .map(|(item, _)| Anchor::Item(file, item)),
            On::Note(note, part) => Some(Anchor::Note(file, *note, *part)),
            On::Risk(risk) => Some(Anchor::Risk(file, *risk)),
            On::File | On::Hidden | On::Thread(..) => None,
        }
    }

    pub fn set_focus(&mut self, focus: Vec<Option<FileFocus>>, height: usize) {
        if focus != self.focus {
            let on = self.cursor_line();
            self.focus = focus;
            self.repad();
            self.relayout(height);
            if let Some((id, no, kind)) = on {
                self.goto_line_of(id, no, kind, height);
            }
        }
    }

    /// The hunk line under the cursor by what it says, which outlives a change of padding.
    fn cursor_line(&self) -> Option<(HunkId, usize, LineKind)> {
        let Anchor::Line(id, line) = anchor_of(self.layout.row(self.cursor)?) else {
            return None;
        };
        let text = line_of(&self.files, id, line)?;
        Some((id, text.no, text.kind))
    }

    fn goto_line_of(&mut self, id: HunkId, no: usize, kind: LineKind, height: usize) {
        let hunk = self
            .files
            .get(id.file)
            .and_then(|file| file.hunks.get(id.hunk));
        let line = hunk.and_then(|hunk| {
            hunk.lines
                .iter()
                .position(|text| text.no == no && text.kind == kind)
        });
        let rows = self.layout.window(0, self.layout.len());
        if let Some(row) = line.and_then(|line| anchor::find(rows, Anchor::Line(id, line))) {
            self.cursor = row;
            self.reveal(height);
        }
    }

    fn repad(&mut self) {
        let (files, padded) = self
            .source
            .iter()
            .enumerate()
            .map(|(at, file)| {
                let source = self.focus.get(at).and_then(Option::as_ref);
                source
                    .and_then(|focus| focus.note.source.as_ref())
                    .and_then(|source| pad(file, source))
                    .map_or_else(|| (file.clone(), None), |(file, own)| (file, Some(own)))
            })
            .unzip();
        self.files = files;
        self.padded = padded;
    }

    /// The new side of each file whose text was sent, in file order.
    #[must_use]
    pub fn texts(&self) -> Vec<Option<Vec<String>>> {
        (0..self.source.len())
            .map(|at| {
                let note = &self.focus.get(at)?.as_ref()?.note;
                note.source
                    .as_ref()
                    .map(|source| source.lines.clone())
                    .or_else(|| (!note.text.is_empty()).then(|| note.text.clone()))
            })
            .collect()
    }

    /// The diff as it was read, without the lines padding added.
    #[must_use]
    pub fn source_files(&self) -> &[FileDiff] {
        &self.source
    }

    /// The lines of a hunk that the diff itself holds.
    fn own(&self, id: HunkId) -> Option<Range<usize>> {
        let lines = self.files.get(id.file)?.hunks.get(id.hunk)?.lines.len();
        let own = self.padded.get(id.file).and_then(Option::as_ref);
        Some(
            own.and_then(|own| own.get(id.hunk).cloned())
                .unwrap_or(0..lines),
        )
    }

    /// Opens the lines a gap row left out. False off a gap row.
    pub fn open_gap(&mut self, height: usize) -> bool {
        let Some(&Row::Gap { id, from, lines }) = self.layout.row(self.cursor) else {
            return false;
        };
        let Some(file) = self.files.get(id.file) else {
            return false;
        };
        let Some(hunk) = file.hunks.get(id.hunk) else {
            return false;
        };
        let first = hunk.lines.first().map_or(1, |text| text.no);
        let mut places = places(first, &hunk.lines).skip(from).take(lines);
        let Some(start) = places.next() else {
            return false;
        };
        let end = places.last().unwrap_or(start);
        let Some(key) = self.open_key(id.file) else {
            return false;
        };
        self.opened_lines.insert((key, start, end));
        self.relayout(height);
        true
    }

    /// Why the changes a gap leaves out are hidden.
    #[must_use]
    pub fn gap_reason(&self, id: HunkId, from: usize, lines: usize) -> Option<&'static str> {
        let note = &self.focus.get(id.file)?.as_ref()?.note;
        let hunk = self.files.get(id.file)?.hunks.get(id.hunk)?;
        let left_out = from..from.saturating_add(lines);
        let note = note.hunks.get(id.hunk)?;
        let judged_routine = || {
            first_in(hunk, note, left_out.clone(), |block| {
                (self.matters && routine(block)).then_some("An agent judged these changes routine")
            })
        };
        reason_in(hunk, note, left_out.clone()).map_or_else(judged_routine, safe_to_skip)
    }

    #[must_use]
    pub fn focus(&self) -> &[Option<FileFocus>] {
        &self.focus
    }

    #[must_use]
    pub const fn everything(&self) -> bool {
        self.everything
    }

    #[must_use]
    pub const fn relaxed(&self) -> bool {
        self.relaxed
    }

    /// The cursor stays on its line or file.
    pub fn set_view(&mut self, prefs: DiffPrefs, height: usize) {
        self.set_highlight(prefs.highlight, height);
        let now = (
            self.everything,
            self.relaxed,
            self.threads_hidden,
            self.item_names,
            self.signatures,
            self.matters,
        );
        let next = (
            prefs.everything,
            prefs.relaxed,
            prefs.threads_hidden,
            prefs.item_names,
            prefs.signatures,
            prefs.matters,
        );
        if next != now {
            (
                self.everything,
                self.relaxed,
                self.threads_hidden,
                self.item_names,
                self.signatures,
                self.matters,
            ) = next;
            self.relayout(height);
        }
    }

    /// The cursor stays on its line or file.
    pub fn toggle_everything(&mut self, height: usize) {
        self.everything = !self.everything;
        self.relayout(height);
    }

    #[must_use]
    pub const fn matters(&self) -> bool {
        self.matters
    }

    /// No change while everything is drawn.
    pub fn toggle_matters(&mut self, height: usize) {
        if !self.everything {
            self.matters = !self.matters;
            self.relayout(height);
        }
    }

    /// The change blocks an agent judged routine, whether or not they are left out.
    #[must_use]
    pub fn routine_count(&self) -> usize {
        self.focus
            .iter()
            .flatten()
            .flat_map(|focus| &focus.note.hunks)
            .flat_map(|hunk| &hunk.blocks)
            .filter(|block| routine(block))
            .count()
    }

    /// Why the blocks of a hunk matter, while only those that do are drawn.
    #[must_use]
    pub fn hunk_verdicts(&self, id: HunkId) -> Vec<String> {
        if self.everything || !self.matters {
            return Vec::new();
        }

        self.focus
            .get(id.file)
            .and_then(Option::as_ref)
            .and_then(|focus| focus.note.hunks.get(id.hunk))
            .map_or_default(verdicts)
    }

    fn holds_noise(&self, id: HunkId) -> bool {
        self.focus
            .get(id.file)
            .and_then(Option::as_ref)
            .and_then(|focus| focus.note.hunks.get(id.hunk))
            .is_some_and(|note| note.blocks.iter().any(|block| block.reason.is_some()))
    }

    /// No change while everything is drawn.
    pub fn toggle_relaxed(&mut self, height: usize) {
        if !self.everything {
            self.relaxed = !self.relaxed;
            self.relayout(height);
        }
    }

    #[must_use]
    pub fn is_open(&self, file: usize) -> bool {
        self.open_key(file)
            .is_some_and(|key| self.opened.contains(&key))
    }

    /// Files hidden whole plus hunks with hidden changes, in either view.
    #[must_use]
    pub fn churn(&self) -> usize {
        self.churn_files
            .len()
            .saturating_add(self.churn_hunks.len())
    }

    /// Why `file` is hidden whole, while everything is drawn.
    #[must_use]
    pub fn file_churn(&self, file: usize) -> Option<String> {
        if !self.everything || !self.churn_files.contains(&file) {
            return None;
        }
        let note = &self.focus.get(file)?.as_ref()?.note;
        Some(why_hidden(note))
    }

    /// Why changes in a hunk are hidden, while everything is drawn.
    #[must_use]
    pub fn hunk_churn(&self, id: HunkId) -> Option<String> {
        if !self.everything || !self.churn_hunks.contains(&id) {
            return None;
        }
        let note = self.focus.get(id.file)?.as_ref()?.note.hunks.get(id.hunk)?;
        let reasons: BTreeSet<&str> = note
            .blocks
            .iter()
            .filter_map(|block| block.reason.as_ref())
            .map(|reason| reason.as_str())
            .collect();
        Some(reasons.into_iter().collect::<Vec<_>>().join(", "))
    }

    #[must_use]
    pub fn hidden_count(&self) -> usize {
        let rows = self.layout.window(0, self.layout.len());
        rows.iter()
            .filter(|row| matches!(row, Row::Hidden { file: Some(_) }))
            .count()
    }

    pub fn pick_row(&mut self, row: usize, height: usize) {
        self.cursor = row.min(self.last_row());
        self.reveal(height);
    }

    #[must_use]
    pub fn on_hidden_file(&self) -> bool {
        matches!(
            self.layout.row(self.cursor),
            Some(Row::Hidden { file: Some(_) } | Row::Why { .. })
        )
    }

    fn in_hidden_section(&self) -> bool {
        matches!(
            self.layout.row(self.cursor),
            Some(Row::Hidden { .. } | Row::Why { .. })
        )
    }

    pub fn goto_hidden(&mut self, file: usize, height: usize) -> bool {
        let row = self
            .layout
            .window(0, self.layout.len())
            .iter()
            .position(|row| matches!(row, Row::Hidden { file: Some(at) } if *at == file));
        self.jump(row, height)
    }

    pub fn toggle_hidden(&mut self, height: usize) -> bool {
        let Some(&Row::Hidden { file: Some(file) }) = self.layout.row(self.cursor) else {
            return false;
        };
        if self.is_open(file) {
            self.set_open(file, false, height);
        } else {
            self.open_file(file, height);
        }
        true
    }

    #[must_use]
    pub fn on_gap(&self) -> bool {
        matches!(self.layout.row(self.cursor), Some(Row::Gap { .. }))
    }

    #[must_use]
    pub fn on_item(&self) -> bool {
        matches!(self.layout.row(self.cursor), Some(Row::Item { .. }))
    }

    #[must_use]
    pub fn item(&self, file: usize, item: usize) -> Option<&ItemNote> {
        self.focus.get(file)?.as_ref()?.note.items.get(item)
    }

    /// Scrolls to the lines a list row is about and selects them, unfolding what hides them.
    ///
    /// # Errors
    /// The diff holds no such file, or none of those lines.
    pub fn show_code(&mut self, code: &CodeRef, height: usize) -> Result<(), Missed> {
        let file = self.file_of(code).ok_or(Missed::File)?;
        self.mark = None;
        self.shown = None;
        if !self.open_file(file, height) {
            return Err(Missed::File);
        }
        let Some(lines) = &code.lines else {
            let row = self.layout.file_row(file);
            self.jump(row, height);
            return Ok(());
        };
        self.folds.retain(|fold| fold.file != file);
        self.relayout(height);
        if !self.draws_all(file, lines, code.old)
            && !code.old
            && let Some(key) = self.open_key(file)
        {
            self.opened_lines
                .insert((key, *lines.start(), *lines.end()));
            self.relayout(height);
        }
        let mut rows = self.rows_of(file, lines, code.old);
        let first = rows.next().ok_or(Missed::Lines)?;
        let last = rows.last().unwrap_or(first);
        self.shown = Some((first, last));
        self.cursor = first;
        let above = first.saturating_sub(height / 3);
        self.top = above.min(self.max_top(height.max(1)));
        self.reveal(height);
        Ok(())
    }

    fn file_of(&self, code: &CodeRef) -> Option<usize> {
        (0..self.files.len()).find(|&file| {
            let (name, number) = repo_key(&self.repos, file);
            let repo = code.repo.is_empty() || name.eq_ignore_ascii_case(&code.repo);
            let pr = code.pr.is_none() || number == code.pr;
            repo && pr
                && self
                    .files
                    .get(file)
                    .is_some_and(|found| found.path == code.path)
        })
    }

    fn draws_all(&self, file: usize, lines: &RangeInclusive<usize>, old: bool) -> bool {
        let drawn: BTreeSet<usize> = self
            .layout
            .window(0, self.layout.len())
            .iter()
            .filter_map(|row| self.row_line(row, old))
            .filter(|(id, _, _)| id.file == file)
            .map(|(_, no, _)| no)
            .collect();
        lines.clone().all(|no| drawn.contains(&no))
    }

    /// The drawn rows of `file` that show one of `lines` on a side, top down.
    fn rows_of<'a>(
        &'a self,
        file: usize,
        lines: &'a RangeInclusive<usize>,
        old: bool,
    ) -> impl Iterator<Item = usize> + 'a {
        self.layout
            .window(0, self.layout.len())
            .iter()
            .enumerate()
            .filter(move |(_, row)| {
                self.row_line(row, old)
                    .is_some_and(|(id, no, _)| id.file == file && lines.contains(&no))
            })
            .map(|(at, _)| at)
    }

    /// From an item row to the item's first changed line, showing the whole file when the focused view or a fold left
    /// it out. False off an item row, or when the diff holds no line of the item.
    pub fn goto_item(&mut self, height: usize) -> bool {
        let Some(&Row::Item { file, item }) = self.layout.row(self.cursor) else {
            return false;
        };
        let Some(item) = self.item(file, item) else {
            return false;
        };
        let old = item.status == ItemStatus::Removed;
        let line = |at: u32| usize::try_from(at).unwrap_or(usize::MAX);
        let lines = line(item.start)..=line(item.end);
        if let Some(row) = self.changed_row(file, &lines, old) {
            return self.jump(Some(row), height);
        }
        self.folds.retain(|id| id.file != file);
        if !self.is_open(file) {
            self.set_open(file, true, height);
        }
        self.relayout(height);
        let row = self.item_row(file, &lines, old);
        self.jump(row, height)
    }

    /// The first drawn row of `file` that changes one of `lines` on a side, else the first that shows one.
    fn item_row(&self, file: usize, lines: &RangeInclusive<usize>, old: bool) -> Option<usize> {
        self.changed_row(file, lines, old).or_else(|| {
            self.layout
                .window(0, self.layout.len())
                .iter()
                .position(|row| {
                    self.row_line(row, old)
                        .is_some_and(|(id, no, _)| id.file == file && lines.contains(&no))
                })
        })
    }

    /// As `item_row`, but only a row that changes the item. On the new side that includes a line removed inside it.
    fn changed_row(&self, file: usize, lines: &RangeInclusive<usize>, old: bool) -> Option<usize> {
        self.layout
            .window(0, self.layout.len())
            .iter()
            .position(|row| {
                let changed = self.row_line(row, old).is_some_and(|(id, no, kind)| {
                    id.file == file && lines.contains(&no) && kind != LineKind::Context
                });
                changed || (!old && self.removes_inside(row, file, lines))
            })
    }

    fn removes_inside(&self, row: &Row, file: usize, lines: &RangeInclusive<usize>) -> bool {
        let (id, at) = match *row {
            Row::Removed { id, line }
            | Row::Pair {
                id,
                removed: Some(line),
                ..
            } => (id, line),
            Row::File { .. }
            | Row::Item { .. }
            | Row::Note { .. }
            | Row::Loose { .. }
            | Row::Thread { .. }
            | Row::Hidden { .. }
            | Row::Why { .. }
            | Row::Risk { .. }
            | Row::Hunk { .. }
            | Row::Context { .. }
            | Row::Added { .. }
            | Row::Pair { removed: None, .. }
            | Row::Gap { .. } => return false,
        };
        let before = (0..at)
            .rev()
            .filter_map(|line| line_of(&self.files, id, line))
            .find(|line| line.kind != LineKind::Removed);
        id.file == file
            && before.is_some_and(|line| lines.contains(&line.no) && line.no < *lines.end())
    }

    /// The line a row shows of one side: its hunk, its number on that side and its kind.
    fn row_line(&self, row: &Row, old: bool) -> Option<(HunkId, usize, LineKind)> {
        let (id, at, was) = match *row {
            Row::Removed { id, line } | Row::Added { id, line } => (id, Some(line), None),
            Row::Pair { id, removed, added } => (id, if old { removed } else { added }, None),
            Row::Context { id, line, old: was } => (id, Some(line), old.then_some(was)),
            Row::File { .. }
            | Row::Item { .. }
            | Row::Note { .. }
            | Row::Loose { .. }
            | Row::Thread { .. }
            | Row::Hidden { .. }
            | Row::Why { .. }
            | Row::Risk { .. }
            | Row::Hunk { .. }
            | Row::Gap { .. } => return None,
        };
        let line = line_of(&self.files, id, at?)?;
        let side = match line.kind {
            LineKind::Added => !old,
            LineKind::Removed => old,
            LineKind::Context => true,
        };
        side.then_some((id, was.unwrap_or(line.no), line.kind))
    }

    pub fn open_file(&mut self, file: usize, height: usize) -> bool {
        if self.layout.file_row(file).is_none() {
            self.set_open(file, true, height);
        }
        self.goto_file(file, height)
    }

    fn set_open(&mut self, file: usize, open: bool, height: usize) {
        let Some(key) = self.open_key(file) else {
            return;
        };
        if open {
            self.opened.insert(key);
        } else {
            self.opened.remove(&key);
        }
        self.relayout(height);
    }

    fn open_key(&self, file: usize) -> Option<(String, usize)> {
        let path = &self.files.get(file)?.path;
        let before = self.files.iter().take(file);
        Some((path.clone(), before.filter(|one| one.path == *path).count()))
    }

    fn hidden_files(&self, mask: &[Shown]) -> Vec<usize> {
        let mut hidden: Vec<usize> = mask
            .iter()
            .enumerate()
            .filter(|(_, shown)| **shown == Shown::Hidden)
            .map(|(file, _)| file)
            .collect();
        hidden.sort_by_cached_key(|&file| (self.has_sentence(file), self.reason_key(file)));
        hidden
    }

    fn reason_key(&self, file: usize) -> Vec<String> {
        let focus = self.focus.get(file).and_then(Option::as_ref);
        let mut key: Vec<String> = focus
            .map_or_default(|focus| reasons(&focus.note))
            .iter()
            .map(|reason| reason.as_str().to_owned())
            .collect();
        key.sort_unstable();
        key
    }

    fn has_sentence(&self, file: usize) -> bool {
        let focus = self.focus.get(file).and_then(Option::as_ref);
        focus.is_some_and(|focus| {
            reasons(&focus.note)
                .into_iter()
                .any(|reason| safe_to_skip(*reason).is_some())
        })
    }

    fn group_heads(&self, listed: &[usize]) -> Vec<usize> {
        let mut last = Vec::new();
        listed
            .iter()
            .filter(|&&file| {
                let key = self.reason_key(file);
                let opens = self.has_sentence(file) && key != last;
                last = key;
                opens
            })
            .copied()
            .collect()
    }

    #[must_use]
    pub fn listed(&self) -> Vec<ListRow> {
        let mut rows = list_rows(&self.files, &self.repos);
        if !self.everything {
            rows.retain(|row| {
                !matches!(row, ListRow::File { file, .. } if self.mask.get(*file) == Some(&Shown::Hidden))
            });
        }
        rows
    }

    /// Counted whichever view is drawn.
    #[must_use]
    pub fn hidden(&self) -> (usize, u64) {
        hidden(&self.files, &self.mask)
    }

    /// What the index holds of a hunk; absent when its repo does not say.
    #[must_use]
    pub fn hunk_index(&self, id: HunkId) -> Option<HunkIndex> {
        let files = repo_of(&self.repos, id.file)?.index.as_deref()?;
        // As the diff reads: padding widens a header.
        let file = self.source.get(id.file)?;
        let hunk = file.hunks.get(id.hunk)?;
        let lines = hunk.lines.iter().map(|line| {
            let mark = match line.kind {
                LineKind::Added => '+',
                LineKind::Removed => '-',
                LineKind::Context => ' ',
            };
            format!("\n{mark}{}", line.text)
        });
        let text: String = std::iter::once(hunk.header.clone()).chain(lines).collect();
        Some(HunkIndex::of(files, &file.path, &text))
    }

    #[must_use]
    pub fn cursor_hunk_index(&self) -> Option<HunkIndex> {
        self.layout
            .row(self.cursor)
            .and_then(hunk_of)
            .and_then(|id| self.hunk_index(id))
    }

    #[must_use]
    pub fn cursor_hunk_hides_changes(&self) -> bool {
        !self.everything
            && self
                .layout
                .row(self.cursor)
                .and_then(hunk_of)
                .is_some_and(|id| hides_change(&self.files, &self.mask, id))
    }

    #[must_use]
    pub fn files(&self) -> &[FileDiff] {
        &self.files
    }

    #[must_use]
    pub const fn findings(&self) -> &Findings {
        &self.findings
    }

    #[must_use]
    pub const fn risks(&self) -> &Risks {
        &self.risks
    }

    pub fn set_risks(&mut self, risks: Risks, height: usize) -> bool {
        if risks == self.risks {
            return false;
        }
        self.risks = risks;
        self.relayout(height);
        true
    }

    /// Keeps marks from now on: `reviews` names each file's review. Viewed hunks are folded.
    pub fn set_viewed(&mut self, reviews: Vec<String>, viewed: Viewed, height: usize) {
        let opened = self.opened_viewed();
        self.viewing = Viewing::new(&self.source, reviews, viewed);
        let folds: Vec<HunkId> = self
            .hunk_ids()
            .filter(|id| self.viewing.is_viewed(id.file, id.hunk))
            .filter(|id| {
                let key = self.viewing.key(id.file, id.hunk);
                !key.is_some_and(|key| opened.contains(&key))
            })
            .collect();
        self.folds.extend(folds);
        self.relayout(height);
    }

    /// Marks the hunk at the cursor, or every chunk of the file on its header, folding what becomes viewed. The review
    /// whose marks changed, with them; `None` with no marks kept or nothing there to mark.
    pub fn toggle_viewed(&mut self, height: usize) -> Option<(String, BTreeSet<Seen>)> {
        let row = self.layout.row(self.cursor)?;
        let (file, only) = if let Some(id) = hunk_of(row) {
            (id.file, Some(id.hunk))
        } else {
            let Row::File { file } = *row else {
                return None;
            };
            (file, None)
        };
        let (review, seen, viewed) = self.viewing.toggle(file, only)?;
        let hunks = self.source.get(file).map_or(0, |diff| diff.hunks.len());
        for hunk in (0..hunks).filter(|&hunk| only.is_none_or(|one| one == hunk)) {
            let id = HunkId { file, hunk };
            if viewed {
                self.folds.insert(id);
            } else {
                self.folds.remove(&id);
            }
        }
        let marked = HunkId {
            file,
            hunk: only.unwrap_or(usize::MAX),
        };
        let next = (self.since_view && viewed)
            .then(|| self.unviewed_after(marked))
            .flatten();
        if let Some(id) = next.or_else(|| only.map(|hunk| HunkId { file, hunk })) {
            self.cursor_to_header(id);
        }
        self.relayout(height);
        Some((review, seen))
    }

    /// The first unviewed hunk past `from`, else the last before it.
    fn unviewed_after(&self, from: HunkId) -> Option<HunkId> {
        let unviewed = || {
            self.hunk_ids()
                .filter(|id| !self.viewing.is_viewed(id.file, id.hunk))
        };
        unviewed()
            .find(|id| (id.file, id.hunk) > (from.file, from.hunk))
            .or_else(|| unviewed().last())
    }

    /// Viewed chunks that are open, or were before a re-read.
    fn opened_viewed(&self) -> BTreeSet<(String, Seen)> {
        let open = self
            .hunk_ids()
            .filter(|id| !self.folds.contains(id))
            .filter(|id| self.viewing.is_viewed(id.file, id.hunk))
            .filter_map(|id| self.viewing.key(id.file, id.hunk));
        self.viewing.opened().iter().cloned().chain(open).collect()
    }

    /// True when the since-view scope has a diff and every chunk of it is viewed.
    #[must_use]
    pub fn caught_up(&self) -> bool {
        self.since_view
            && !self.files.is_empty()
            && (0..self.files.len()).all(|file| self.viewing.all_viewed(file))
    }

    /// True when the host keeps viewed marks for this diff.
    #[must_use]
    pub const fn keeps_viewed(&self) -> bool {
        self.viewing.kept()
    }

    #[must_use]
    pub fn is_viewed(&self, id: HunkId) -> bool {
        self.viewing.is_viewed(id.file, id.hunk)
    }

    #[must_use]
    pub const fn since_view(&self) -> bool {
        self.since_view
    }

    /// How many chunks the since-view scope leaves out.
    #[must_use]
    pub fn viewed_count(&self) -> usize {
        self.viewing.count()
    }

    pub fn toggle_since_view(&mut self, height: usize) {
        self.since_view = !self.since_view;
        self.relayout(height);
    }

    fn hunk_ids(&self) -> impl Iterator<Item = HunkId> {
        self.files
            .iter()
            .enumerate()
            .flat_map(|(file, diff)| (0..diff.hunks.len()).map(move |hunk| HunkId { file, hunk }))
    }

    /// The hunks of `file` that hold an unresolved thread or a flagged risk.
    fn held_hunks(
        &self,
        file: usize,
        spots: &[ThreadSpot],
        flagged: &[(Option<usize>, usize)],
    ) -> BTreeSet<usize> {
        let unresolved = spots.iter().filter(|spot| {
            self.threads
                .get(spot.thread)
                .is_some_and(|thread| !thread.resolved)
        });
        let hunks = self.files.get(file).map_or(&[][..], |diff| &diff.hunks);
        let holds = |hunk: &Hunk, spot: &ThreadSpot| {
            let old = |line: &DiffLine| line.kind == LineKind::Removed;
            let on = |line: &DiffLine| Some(line.no) == spot.line && old(line) == spot.old;
            hunk.lines.iter().any(on)
        };
        let threaded =
            unresolved.filter_map(|spot| hunks.iter().position(|hunk| holds(hunk, spot)));
        threaded
            .chain(flagged.iter().filter_map(|&(hunk, _)| hunk))
            .collect()
    }

    /// `applied` with the viewed hunks masked out, and a file of only viewed chunks hidden. A hunk with an unresolved
    /// thread or a risk stays, and so does a file with a held finding.
    fn without_viewed(
        &self,
        applied: &[Shown],
        notes: &[Vec<usize>],
        risks: &[Vec<(Option<usize>, usize)>],
        threads: &[Vec<ThreadSpot>],
    ) -> Vec<Shown> {
        let under = |file: usize| {
            let flagged = risks.get(file).map_or(&[][..], Vec::as_slice);
            let spots = threads.get(file).map_or(&[][..], Vec::as_slice);
            let listed = !flagged.is_empty() || notes.get(file).is_some_and(|on| !on.is_empty());
            (self.held_hunks(file, spots, flagged), listed)
        };
        self.files
            .iter()
            .enumerate()
            .map(|(file, diff)| {
                let shown = applied.get(file).cloned().unwrap_or(Shown::All);
                let (held, listed) = under(file);
                if self.viewing.all_viewed(file) && held.is_empty() && !listed {
                    return Shown::Hidden;
                }
                self.unviewed_in(file, diff, &held, shown)
            })
            .collect()
    }

    fn unviewed_in(
        &self,
        file: usize,
        diff: &FileDiff,
        held: &BTreeSet<usize>,
        shown: Shown,
    ) -> Shown {
        if !(0..diff.hunks.len()).any(|hunk| self.viewing.is_viewed(file, hunk)) {
            return shown;
        }
        let unviewed = |hunks: Vec<Vec<bool>>| self.viewing.masked(file, held, hunks);
        match shown {
            Shown::Hidden => Shown::Hidden,
            Shown::All => Shown::Lines(unviewed(
                diff.hunks
                    .iter()
                    .map(|hunk| vec![true; hunk.lines.len()])
                    .collect(),
            )),
            Shown::Lines(hunks) => Shown::Lines(unviewed(hunks)),
            Shown::Folded(hunks) => Shown::Folded(unviewed(hunks)),
        }
    }

    /// The cursor stays on its line. True when they differ from those shown.
    pub fn set_findings(&mut self, findings: Findings, height: usize) -> bool {
        if findings == self.findings {
            return false;
        }
        self.findings = findings;
        self.relayout(height);
        true
    }

    #[must_use]
    pub const fn threads(&self) -> &Threads {
        &self.threads
    }

    pub fn set_threads(&mut self, threads: Threads, height: usize) -> bool {
        if threads == self.threads {
            return false;
        }
        let held = match self.layout.row(self.cursor) {
            Some(Row::Thread { thread, part, .. }) => self
                .threads
                .get(*thread)
                .map(|found| (found.id.clone(), *part)),
            _ => None,
        };
        let offset = self.cursor.saturating_sub(self.top);
        self.threads = threads;
        self.relayout(height);
        if let Some((id, part)) = held {
            self.follow_thread(&id, part, height);
        }
        self.top = self
            .cursor
            .saturating_sub(offset)
            .min(self.max_top(height.max(1)));
        self.reveal(height);
        true
    }

    fn follow_thread(&mut self, id: &str, part: usize, height: usize) {
        let rows = self.layout.window(0, self.layout.len());
        let find = |wanted: usize| {
            rows.iter().position(|row| {
                matches!(row, Row::Thread { thread, part: at, .. }
                    if *at == wanted && self.threads.get(*thread).is_some_and(|found| found.id == id))
            })
        };
        let gone = || {
            rows.get(..=self.cursor)?
                .iter()
                .rposition(|row| !matches!(row, Row::Thread { .. }))
        };
        if let Some(at) = find(part).or_else(|| find(0)).or_else(gone) {
            self.cursor = at;
            self.reveal(height);
        }
    }

    #[must_use]
    pub const fn threads_hidden(&self) -> bool {
        self.threads_hidden
    }

    pub fn toggle_threads(&mut self, height: usize) {
        self.threads_hidden = !self.threads_hidden;
        self.relayout(height);
    }

    #[must_use]
    pub const fn item_names(&self) -> bool {
        self.item_names
    }

    /// The cursor stays on its line or file.
    pub fn toggle_item_names(&mut self, height: usize) {
        self.item_names = !self.item_names;
        self.relayout(height);
    }

    #[must_use]
    pub const fn highlight(&self) -> Highlight {
        self.highlight
    }

    pub fn set_highlight(&mut self, highlight: Highlight, height: usize) {
        if self.highlight == highlight {
            return;
        }
        self.highlight = highlight;
        // A word-diff row draws other text by character, so it may wrap to other lines.
        let height = height.max(1);
        self.top = self.top.min(self.max_top(height));
        self.reveal(height);
    }

    #[must_use]
    pub const fn signatures(&self) -> Signatures {
        self.signatures
    }

    /// The cursor stays on its line or file.
    pub fn set_signatures(&mut self, signatures: Signatures, height: usize) {
        if self.signatures != signatures {
            self.signatures = signatures;
            self.relayout(height);
        }
    }

    #[must_use]
    pub fn thread_open(&self, index: usize) -> bool {
        self.threads.is_open(index, &self.toggled_threads)
    }

    /// Whether the cursor is on a removed line, whose number is the old side's.
    #[must_use]
    pub fn on_removed(&self) -> bool {
        matches!(self.cursor_line(), Some((_, _, LineKind::Removed)))
    }

    #[must_use]
    pub fn thread_at_cursor(&self) -> Option<&Thread> {
        match self.layout.row(self.cursor) {
            Some(Row::Thread { thread, .. }) => self.threads.item(*thread),
            _ => None,
        }
    }

    #[must_use]
    pub fn on_thread(&self) -> bool {
        matches!(self.layout.row(self.cursor), Some(Row::Thread { .. }))
    }

    pub fn toggle_thread(&mut self, height: usize) -> bool {
        let Some(Row::Thread { thread, part, .. }) = self.layout.row(self.cursor).copied() else {
            return false;
        };
        let Some(key) = self.threads.get(thread).map(toggle_key) else {
            return false;
        };
        if !self.toggled_threads.remove(&key) {
            self.toggled_threads.insert(key);
        }
        self.cursor = self.cursor.saturating_sub(part);
        self.relayout(height);
        true
    }

    #[must_use]
    pub const fn layout(&self) -> &Layout {
        &self.layout
    }

    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    #[must_use]
    pub const fn top(&self) -> usize {
        self.top
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    #[must_use]
    pub fn visible(&self, height: usize) -> &[Row] {
        self.layout.window(self.top, height)
    }

    /// The window follows only when the cursor leaves it.
    pub fn move_cursor(&mut self, step: Move, height: usize) {
        self.cursor = shifted(self.cursor, step, self.last_row());
        self.reveal(height);
    }

    /// The cursor stays in the window.
    pub fn scroll(&mut self, step: Move, height: usize) {
        let height = height.max(1);
        self.top = shifted(self.top, step, self.max_top(height));
        let bottom = self.last_fitting(self.top, height);
        self.cursor = self.cursor.clamp(self.top, bottom);
    }

    /// One row of overlap.
    pub fn page(&mut self, step: Move, height: usize) {
        let paged = match step {
            Move::Down(pages) => {
                let rows = self.last_fitting(self.top, height).saturating_sub(self.top);
                Move::Down(rows.max(1).saturating_mul(pages))
            }
            Move::Up(pages) => {
                let first = self.first_fitting(self.cursor, height);
                let rows = self.cursor.saturating_sub(first);
                Move::Up(rows.max(1).saturating_mul(pages))
            }
        };
        self.move_cursor(paged, height);
    }

    /// False when there is none.
    pub fn next_hunk(&mut self, height: usize) -> bool {
        let found = (self.cursor.saturating_add(1)..self.layout.len())
            .find(|&ix| matches!(self.layout.row(ix), Some(Row::Hunk { .. })));
        self.jump(found, height)
    }

    /// False when there is none.
    pub fn prev_hunk(&mut self, height: usize) -> bool {
        let found = (0..self.cursor)
            .rev()
            .find(|&ix| matches!(self.layout.row(ix), Some(Row::Hunk { .. })));
        self.jump(found, height)
    }

    /// False for a missing file.
    pub fn goto_file(&mut self, file: usize, height: usize) -> bool {
        self.jump(self.layout.file_row(file), height)
    }

    #[must_use]
    pub fn current_file(&self) -> Option<usize> {
        match self.layout.row(self.cursor)? {
            Row::File { file }
            | Row::Note { file, .. }
            | Row::Why { file }
            | Row::Risk { file, .. }
            | Row::Item { file, .. } => Some(*file),
            Row::Hidden { file } | Row::Thread { file, .. } => *file,
            Row::Hunk { id, .. }
            | Row::Context { id, .. }
            | Row::Removed { id, .. }
            | Row::Added { id, .. }
            | Row::Gap { id, .. }
            | Row::Pair { id, .. } => Some(id.file),
            Row::Loose { .. } => None,
        }
    }

    /// False on the last one.
    pub fn next_file(&mut self, height: usize) -> bool {
        if self.in_hidden_section() {
            return false;
        }
        let from = self.current_file().map_or(0, |file| file.saturating_add(1));
        let next = (from..self.files.len()).find(|&next| self.layout.file_row(next).is_some());
        next.is_some_and(|file| self.goto_file(file, height))
    }

    /// Of the current file, or the one before when already on it.
    pub fn prev_file(&mut self, height: usize) -> bool {
        if self.in_hidden_section() {
            let last = (0..self.files.len())
                .rev()
                .find(|&file| self.layout.file_row(file).is_some());
            return last.is_some_and(|file| self.goto_file(file, height));
        }
        let Some(file) = self.current_file() else {
            return false;
        };
        let start = self.layout.file_row(file);
        let target = if start == Some(self.cursor) {
            (0..file)
                .rev()
                .find(|&prev| self.layout.file_row(prev).is_some())
        } else {
            Some(file)
        };
        target.is_some_and(|prev| self.goto_file(prev, height))
    }

    /// The cursor stays on its line.
    pub fn set_mode(&mut self, mode: Mode, height: usize) {
        if mode != self.mode {
            self.mode = mode;
            self.relayout(height);
        }
    }

    /// Moves the cursor to the first row of `bucket`, one of the `buckets` [`Self::minimap`] drew.
    pub fn pick_minimap(&mut self, bucket: usize, buckets: usize, height: usize) {
        let rows = self.layout.len();
        let row = bucket
            .saturating_mul(rows)
            .checked_div(buckets.min(rows))
            .unwrap_or_default();
        self.pick_row(row, height);
    }

    /// On a file header, folds the file's hunks, or opens them when all are folded.
    fn toggle_file_fold(&mut self, file: usize, height: usize) {
        let hunks = self.files.get(file).map_or(0, |diff| diff.hunks.len());
        let ids = (0..hunks).map(|hunk| HunkId { file, hunk });
        if ids.clone().all(|id| self.folds.contains(&id)) {
            ids.for_each(|id| {
                self.folds.remove(&id);
            });
        } else {
            ids.for_each(|id| {
                self.folds.insert(id);
            });
        }
        self.relayout(height);
    }

    /// The cursor lands on its header.
    pub fn toggle_fold(&mut self, height: usize) {
        if let Some(&Row::File { file }) = self.layout.row(self.cursor) {
            self.toggle_file_fold(file, height);
            return;
        }
        let Some(id) = self.layout.row(self.cursor).and_then(hunk_of) else {
            return;
        };
        if !self.folds.remove(&id) {
            self.folds.insert(id);
        }
        self.cursor_to_header(id);
        self.relayout(height);
    }

    pub fn fold_all(&mut self, height: usize) {
        for (file, diff) in self.files.iter().enumerate() {
            for hunk in 0..diff.hunks.len() {
                self.folds.insert(HunkId { file, hunk });
            }
        }
        self.relayout(height);
    }

    pub fn expand_all(&mut self, height: usize) {
        self.folds.clear();
        self.relayout(height);
    }

    pub const fn clear_selection(&mut self) {
        self.mark = None;
    }

    pub const fn toggle_selection(&mut self) {
        self.mark = match self.mark {
            Some(_) => None,
            None => Some(self.cursor),
        };
        self.shown = None;
    }

    #[must_use]
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.mark.map_or_else(
            || self.shown.filter(|(first, _)| *first == self.cursor),
            |mark| Some((mark.min(self.cursor), mark.max(self.cursor))),
        )
    }

    #[must_use]
    pub const fn comments(&self) -> &Comments {
        &self.comments
    }

    pub fn set_repos(&mut self, repos: Vec<RepoSection>) {
        self.repos = repos;
        self.place_comments();
    }

    #[must_use]
    pub fn draft_comment(&self, side: Side) -> Option<Comment> {
        self.draft_at(self.cursor, side)
    }

    /// The lines of rows `from` to `to` a PR comment would cover, in either order. None unless
    /// both ends are lines of one file. With no `side`, each row's own.
    #[must_use]
    pub fn pr_lines(&self, from: usize, to: usize, side: Option<Side>) -> Option<PrLines> {
        let (first, last) = (from.min(to), from.max(to));
        let side = side.unwrap_or(Side::New);
        let start = self.draft_at(first, side)?;
        let end = self.draft_at(last, side)?;
        let file = hunk_of(self.layout.row(last)?)?.file;
        if hunk_of(self.layout.row(first)?)?.file != file {
            return None;
        }
        let mut before = 0_usize;
        let section = self.repos.iter().find(|section| {
            before = before.saturating_add(section.files);
            file < before
        })?;
        let line = u64::try_from(end.no).ok()?;
        let crossed = start.side != end.side;

        Some(PrLines {
            repo: format!("{}#{}", section.name, section.head.as_ref()?.number),
            path: end.path,
            line,
            start: u64::try_from(start.no)
                .ok()
                .filter(|start| crossed || *start < line),
            start_left: start.side == Side::Old,
            left: end.side == Side::Old,
        })
    }

    fn draft_at(&self, at: usize, side: Side) -> Option<Comment> {
        let row = self.layout.row(at)?;
        let line = match (row, anchor_of(row)) {
            (Row::Gap { .. }, _) => return None,
            (
                Row::Pair {
                    removed: Some(removed),
                    ..
                },
                _,
            ) if side == Side::Old => *removed,
            (_, Anchor::Line(_, line)) => line,
            _ => return None,
        };
        self.comments
            .draft(&self.files, &self.repos, hunk_of(row)?, line)
    }

    pub fn save_comment(&mut self, comment: Comment) {
        self.comments.save(comment);
        self.place_comments();
    }

    #[must_use]
    pub fn comments_at_cursor(&self) -> Vec<usize> {
        self.comment_rows()
            .iter()
            .filter_map(|&(row, index)| (row == self.cursor).then_some(index))
            .collect()
    }

    pub fn remove_comment(&mut self) -> bool {
        let mut here = self.comments_at_cursor();
        here.sort_by_key(|index| {
            self.comments
                .items()
                .get(*index)
                .is_some_and(|comment| comment.side == Side::Old)
        });
        let removed = here
            .first()
            .is_some_and(|index| self.comments.remove(*index));
        self.place_comments();
        removed
    }

    #[must_use]
    pub fn outdated_comments(&self) -> usize {
        let found = self.comments.locate_all(&self.files, &self.repos);
        found.iter().filter(|spot| spot.is_none()).count()
    }

    pub fn drop_outdated_comments(&mut self) {
        self.comments.drop_outdated(&self.files, &self.repos);
        self.place_comments();
    }

    pub fn remove_sent_comments(&mut self, sent: &[Comment]) {
        self.comments.remove_sent(sent);
        self.place_comments();
    }

    #[must_use]
    pub fn comment_request(&self) -> Option<String> {
        self.comments.request(&self.files, &self.repos)
    }

    #[must_use]
    pub fn comment_notes(&self) -> String {
        self.comments.notes(&self.files, &self.repos)
    }

    #[must_use]
    pub fn repos(&self) -> &[RepoSection] {
        &self.repos
    }

    pub fn keep_cursor_in_view(&mut self, height: usize) {
        self.reveal(height);
    }

    /// `(row, comment index)` in comment order; an outdated comment has no row, one in a folded hunk sits on the hunk header.
    #[must_use]
    pub fn comment_rows(&self) -> &[(usize, usize)] {
        &self.comment_rows
    }

    fn place_comments(&mut self) {
        let located = self.comments.locate_all(&self.files, &self.repos);
        self.place_located(located);
    }

    fn place_located(&mut self, located: Vec<Option<(HunkId, usize)>>) {
        let (indices, lines): (Vec<_>, Vec<_>) = located
            .into_iter()
            .enumerate()
            .filter_map(|(index, spot)| Some((index, spot?)))
            .unzip();
        let rows = self.layout.window(0, self.layout.len());
        self.comment_rows = anchor::find_lines(rows, &lines)
            .into_iter()
            .zip(indices)
            .filter_map(|(row, index)| Some((row?, index)))
            .collect();
    }

    #[must_use]
    pub fn gutter_marks(&self, height: usize) -> Vec<Mark> {
        self.visible(height).iter().map(gutter).collect()
    }

    #[must_use]
    pub fn minimap(&self, buckets: usize) -> Vec<Mark> {
        minimap(&self.layout, buckets)
    }

    /// For `PatchAction`. `None` on a file header or a file that cannot be patched by hunk.
    #[must_use]
    pub fn cursor_hunk_patch(&self) -> Option<String> {
        self.cursor_patch().ok()
    }

    /// [`Self::cursor_hunk_patch`], or why there is none.
    ///
    /// # Errors
    ///
    /// Why there is none.
    pub fn cursor_patch(&self) -> Result<String, PatchRefusal> {
        let file = self.current_file().and_then(|file| self.source.get(file));
        if let Some(file) = file {
            if file.binary {
                return Err(PatchRefusal::Binary);
            }
            if file.status == FileStatus::Renamed {
                return Err(PatchRefusal::Renamed);
            }
        }
        let row = self.layout.row(self.cursor).ok_or(PatchRefusal::NoHunk)?;
        let id = hunk_of(row).ok_or(PatchRefusal::NoHunk)?;
        let own = self.own(id).ok_or(PatchRefusal::NoHunk)?;
        let held = |line: Option<usize>| line.is_some_and(|line| own.contains(&line));
        let on_hunk = match *row {
            Row::Context { line, .. } | Row::Removed { line, .. } | Row::Added { line, .. } => {
                held(Some(line))
            }
            Row::Pair { removed, added, .. } => held(removed) || held(added),
            Row::Gap { from, lines, .. } => {
                from < own.end && from.saturating_add(lines) > own.start
            }
            Row::File { .. }
            | Row::Item { .. }
            | Row::Note { .. }
            | Row::Loose { .. }
            | Row::Thread { .. }
            | Row::Hidden { .. }
            | Row::Why { .. }
            | Row::Risk { .. }
            | Row::Hunk { .. } => true,
        };
        let source = self.source.get(id.file).filter(|_| on_hunk);
        patch::patch_or_reason(source.ok_or(PatchRefusal::NoHunk)?, id.hunk)
    }

    /// New-file line of a context or added row, first line of a header's hunk, none on a file header. A removed row gives its old number, the nearest place the file still has.
    #[must_use]
    pub fn cursor_target(&self) -> Option<(usize, Option<usize>)> {
        self.row_target(self.cursor)
    }

    /// The file and the line to open for the row at `index`.
    #[must_use]
    pub fn row_target(&self, index: usize) -> Option<(usize, Option<usize>)> {
        let row = self.layout.row(index)?;
        match anchor_of(row) {
            Anchor::Loose(..) | Anchor::Hidden(_) | Anchor::Why(_) => None,
            Anchor::Thread(file, thread, _) => {
                let line = self.threads.get(thread).and_then(|found| found.line);
                Some((file?, line.and_then(|line| usize::try_from(line).ok())))
            }
            Anchor::File(file) => Some((file, None)),
            Anchor::Item(file, item) => {
                let item = self.item(file, item);
                let line = item
                    .filter(|item| item.status != ItemStatus::Removed)
                    .and_then(|item| usize::try_from(item.start).ok());
                Some((file, line))
            }
            Anchor::Risk(file, risk) => {
                let lines = self.risks.get(risk).and_then(|risk| risk.lines);
                Some((file, lines.and_then(|(from, _)| usize::try_from(from).ok())))
            }
            Anchor::Note(file, note, _) => {
                Some((file, self.findings.get(note).map(|held| held.line)))
            }
            Anchor::Hunk(id) => {
                let first = self
                    .source
                    .get(id.file)?
                    .hunks
                    .get(id.hunk)?
                    .lines
                    .first()?;
                Some((id.file, Some(first.no)))
            }
            Anchor::Line(id, line) => Some((id.file, Some(line_of(&self.files, id, line)?.no))),
        }
    }

    /// The cursor row when no selection is on.
    #[must_use]
    pub fn selected_text(&self) -> String {
        let (first, last) = self.selection().unwrap_or((self.cursor, self.cursor));
        let count = last.saturating_sub(first).saturating_add(1);
        rows_text(&self.files, self.layout.window(first, count))
    }

    fn cursor_to_header(&mut self, id: HunkId) {
        let header = self
            .layout
            .window(0, self.layout.len())
            .iter()
            .position(|row| matches!(row, Row::Hunk { id: have, .. } if *have == id));
        if let Some(row) = header {
            self.cursor = row;
        }
    }

    fn relayout(&mut self, height: usize) {
        let anchor = self.layout.row(self.cursor).map(anchor_of);
        let notes = self.findings.notes(&self.files);
        let loose = self.findings.loose(&self.files);
        let mut mask = shown(
            &self.files,
            &self.focus,
            &self.padded,
            Choices {
                relaxed: self.relaxed,
                signatures: self.signatures,
                matters: self.matters,
            },
            &self.opened_lines,
        );
        let mut plain: Vec<Shown> = self
            .files
            .iter()
            .enumerate()
            .map(|(at, file)| unpadded(file, self.padded.get(at).and_then(Option::as_ref)))
            .collect();
        let commented = self.comments.locate_all(&self.files, &self.repos);
        reveal_commented(&commented, &mut plain);
        // A file with a held finding shows every line of the diff: focus must not hide what a review flagged.
        let risks = self.risks.placed(&self.files);
        for (((file, under), flagged), plain) in mask.iter_mut().zip(&notes).zip(&risks).zip(&plain)
        {
            if !under.is_empty() || !flagged.is_empty() {
                reveal_diff(file, plain);
            }
        }
        let threads = if self.threads_hidden {
            Placed::default()
        } else {
            self.threads.placed(&self.files, &self.toggled_threads)
        };
        for ((file, spots), plain) in mask.iter_mut().zip(&threads.files).zip(&plain) {
            if !spots.is_empty() {
                reveal_diff(file, plain);
            }
        }
        let listed = self.hidden_files(&mask);
        self.churn_files.clone_from(&listed);
        self.churn_hunks = self
            .files
            .iter()
            .enumerate()
            .flat_map(|(file, diff)| (0..diff.hunks.len()).map(move |hunk| HunkId { file, hunk }))
            .filter(|&id| hides_change(&self.files, &mask, id) && self.holds_noise(id))
            .collect();
        for (file, shown) in mask.iter_mut().enumerate() {
            if self.is_open(file)
                && let Some(plain) = plain.get(file)
            {
                shown.clone_from(plain);
            }
        }
        self.mask = mask;
        let (applied, listed): (&[Shown], &[usize]) = if self.everything {
            (&plain, &[])
        } else {
            (&self.mask, &listed)
        };
        let unviewed = self
            .since_view
            .then(|| self.without_viewed(applied, &notes, &risks, &threads.files));
        let applied = unviewed.as_deref().unwrap_or(applied);
        let items: Vec<usize> = self
            .focus
            .iter()
            .map(|focus| {
                let listed = focus.as_ref().filter(|_| self.item_names);
                listed.map_or(0, |focus| focus.note.items.len())
            })
            .collect();
        let (headed, under) = self.findings.placed(notes);
        let extras = Extras {
            items: &items,
            shown: applied,
            notes: &headed,
            under: &under,
            loose: &loose,
            parts: &self.findings.parts(),
            hidden: listed,
            why: &self.group_heads(listed),
            risks: &risks,
            threads: &threads.files,
            loose_threads: &threads.loose,
        };
        self.layout = Layout::build_noted(&self.files, self.mode, &self.folds, extras);
        self.place_located(commented);
        self.mark = None;
        self.shown = None;
        let found = anchor.and_then(|wanted: Anchor| {
            anchor::find(self.layout.window(0, self.layout.len()), wanted)
        });
        let found = found.or_else(|| anchor.and_then(|wanted| self.nearest_drawn(wanted.file()?)));
        self.cursor = found.unwrap_or(0).min(self.last_row());
        self.top = self.top.min(self.max_top(height.max(1)));
        self.reveal(height);
    }

    /// First drawn file from `file` on, else the last before it.
    fn nearest_drawn(&self, file: usize) -> Option<usize> {
        (file..self.files.len())
            .chain((0..file).rev())
            .find_map(|file| self.layout.file_row(file))
    }

    fn jump(&mut self, row: Option<usize>, height: usize) -> bool {
        let Some(row) = row else {
            return false;
        };
        self.cursor = row;
        self.top = row.min(self.max_top(height.max(1)));
        true
    }

    fn reveal(&mut self, height: usize) {
        let height = height.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else {
            self.top = self.top.max(self.first_fitting(self.cursor, height));
        }
    }

    /// The highest top row from which `end` is still drawn whole.
    fn first_fitting(&self, end: usize, height: usize) -> usize {
        let mut used = 0_usize;
        (0..=end)
            .rev()
            .take(height)
            .take_while(|&row| {
                used = used.saturating_add(self.lines(row));
                used <= height
            })
            .last()
            .unwrap_or(end)
    }

    /// The lowest row drawn whole below `top`, or `top` itself.
    fn last_fitting(&self, top: usize, height: usize) -> usize {
        let mut used = 0_usize;
        (top..self.layout.len())
            .take(height)
            .take_while(|&row| {
                used = used.saturating_add(self.lines(row));
                used <= height
            })
            .last()
            .unwrap_or(top)
    }

    const fn last_row(&self) -> usize {
        self.layout.len().saturating_sub(1)
    }

    fn max_top(&self, height: usize) -> usize {
        self.first_fitting(self.last_row(), height)
    }

    pub fn set_columns(&mut self, columns: Option<Columns>, height: usize) {
        if self.columns == columns {
            return;
        }
        self.columns = columns;
        let height = height.max(1);
        self.top = self.top.min(self.max_top(height));
        self.reveal(height);
    }

    #[must_use]
    pub const fn columns(&self) -> Option<Columns> {
        self.columns
    }

    /// The visual lines a row takes.
    #[must_use]
    pub fn lines(&self, row: usize) -> usize {
        let Some((columns, row)) = self.columns.zip(self.layout.row(row)) else {
            return 1;
        };
        let code = |id: HunkId, line: usize, width: usize| {
            line_of(&self.files, id, line).map_or(1, |line| line_count(&line.text, width))
        };
        let note = |text: &str| line_count(text, columns.note);
        // A glyph and a space lead a finding.
        let finding = |text: &str| note(&format!("* {text}"));
        // A card's detail line, else its buttons.
        let card = |at: usize, part: usize| {
            self.findings
                .card(at)
                .and_then(|card| card.detail.get(part.saturating_sub(1)))
                .map_or(1, |text| note(text))
        };
        match *row {
            Row::Context { id, line, .. } => code(
                id,
                line,
                match self.mode {
                    Mode::Inline => columns.line,
                    Mode::Words => columns.words,
                    Mode::Split => columns.half,
                },
            ),
            Row::Removed { id, line } | Row::Added { id, line } => code(
                id,
                line,
                if self.mode == Mode::Words {
                    columns.words
                } else {
                    columns.line
                },
            ),
            Row::Pair {
                id,
                removed: Some(removed),
                added: Some(added),
            } if self.mode == Mode::Words => line_of(&self.files, id, removed)
                .zip(line_of(&self.files, id, added))
                .map_or(1, |(old, new)| {
                    let (left, right) = line_spans(&old.text, &new.text, self.highlight);
                    let (text, _) = merge_spans(&old.text, &new.text, &left, &right);
                    line_count(&text, columns.words)
                }),
            Row::Pair { id, removed, added } => [removed, added]
                .into_iter()
                .flatten()
                .map(|line| code(id, line, columns.half))
                .max()
                .unwrap_or(1),
            Row::Thread { thread, part, .. } => self
                .threads
                .lines(thread, self.thread_open(thread))
                .get(part)
                .map_or(1, |text| note(text)),
            Row::Note {
                note: at, part: 0, ..
            } => self
                .findings
                .get(at)
                .map_or(1, |held| finding(&finding_text(held, ""))),
            Row::Loose {
                note: Some(at),
                part: 0,
            } => self.findings.get(at).map_or(1, |held| {
                finding(&finding_text(held, &format!("{} ", held.file)))
            }),
            Row::Note { note: at, part, .. }
            | Row::Loose {
                note: Some(at),
                part,
            } => card(at, part),
            Row::Risk { risk, .. } => self
                .risks
                .get(risk)
                .map_or(1, |risk| note(&risk_text(risk))),
            Row::Why { file } => self
                .focus
                .get(file)
                .and_then(Option::as_ref)
                .map_or(1, |focus| note(&why_text(&focus.note))),
            Row::Item { file, item } => self
                .item(file, item)
                .map_or(1, |item| note(&item_label(item))),
            Row::File { .. }
            | Row::Hunk { .. }
            | Row::Gap { .. }
            | Row::Hidden { .. }
            | Row::Loose { note: None, .. } => 1,
        }
    }
}

pub(crate) fn shifted(from: usize, step: Move, max: usize) -> usize {
    match step {
        Move::Down(rows) => from.saturating_add(rows).min(max),
        Move::Up(rows) => from.saturating_sub(rows).min(max),
    }
}

/// Adds the diff's own lines to a mask drawn by function; any other file is drawn whole.
fn reveal_diff(mask: &mut Shown, plain: &Shown) {
    match (mask, plain) {
        (Shown::Folded(mask), Shown::Lines(own)) => {
            for (shown, own) in mask.iter_mut().zip(own) {
                for (shown, own) in shown.iter_mut().zip(own) {
                    *shown |= *own;
                }
            }
        }
        (mask, plain) => mask.clone_from(plain),
    }
}

/// A comment stays on screen where its line is one the padding brought.
fn reveal_commented(located: &[Option<(HunkId, usize)>], plain: &mut [Shown]) {
    for &(id, line) in located.iter().flatten() {
        if let Some(Shown::Lines(hunks)) = plain.get_mut(id.file)
            && let Some(shown) = hunks.get_mut(id.hunk).and_then(|lines| lines.get_mut(line))
        {
            *shown = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_action::{FindingSeverity, HeldMark};
    use ob_diff::parse_diff;
    use ob_proto::gui::FileNote;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::findings::{Card, CardId};

    // Split rows: 0 file, 1 hunk, 2 context, 3-5 pairs, 6 context, 7 hunk, 8 pair, 9 context, 10 file, 11 hunk, 12 pair, 13 context.
    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,5 +1,6 @@
 one
-two
-three
+TWO
+THREE
+extra
 four
@@ -20,2 +21,2 @@
-x
+y
 z
diff --git a/b.rs b/b.rs
--- a/b.rs
+++ b/b.rs
@@ -1,2 +1,1 @@
-gone
 keep
";

    fn state() -> DiffState {
        DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Split)
    }

    fn listed(status: ItemStatus, start: u32) -> ItemNote {
        ItemNote {
            status,
            name: "f".to_owned(),
            from: None,
            signature: false,
            guess: false,
            start,
            end: start,
        }
    }

    fn folded(diff: &DiffState) -> Vec<(usize, usize, bool)> {
        (0..diff.layout().len())
            .filter_map(|row| match diff.layout().row(row) {
                Some(&Row::Hunk { id, folded }) => Some((id.file, id.hunk, folded)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn marking_twice_in_since_view_takes_the_next_hunk_and_never_the_whole_file() {
        let mut diff = state();
        diff.set_viewed(vec!["pr:a/b#1".to_owned(); 2], Viewed::new(), 20);
        diff.toggle_since_view(20);
        diff.next_hunk(20);
        diff.toggle_viewed(20).expect("a first mark");
        diff.toggle_viewed(20).expect("a second mark");

        assert_eq!(folded(&diff), vec![(1, 0, false)]);
    }

    #[test]
    fn a_viewed_hunk_opened_again_stays_open_over_a_re_read() {
        let reviews = || vec!["pr:a/b#1".to_owned(); 2];
        let mut diff = state();
        diff.set_viewed(reviews(), Viewed::new(), 20);
        diff.next_hunk(20);
        let (review, seen) = diff.toggle_viewed(20).expect("a mark");
        diff.toggle_fold(20);
        let mut next = diff.reloaded(
            parse_diff(DIFF).unwrap_or_default(),
            Vec::new(),
            Vec::new(),
            20,
        );
        next.set_viewed(reviews(), Viewed::from([(review, seen)]), 20);

        assert_eq!(folded(&next).first(), Some(&(0, 0, false)));
    }

    #[test]
    fn a_viewed_hunk_stays_folded_over_a_rebased_diff_and_since_view_leaves_it_out() {
        let reviews = || vec!["pr:a/b#1".to_owned(); 2];
        let hunks = |diff: &DiffState| {
            (0..diff.layout().len())
                .filter_map(|row| match diff.layout().row(row) {
                    Some(&Row::Hunk { id, folded }) => Some((id.file, id.hunk, folded)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let mut diff = state();
        diff.set_viewed(reviews(), Viewed::new(), 20);
        diff.next_hunk(20);
        let (review, seen) = diff.toggle_viewed(20).expect("a mark");
        let rebased = DIFF
            .replace("@@ -1,5 +1,6 @@", "@@ -11,5 +11,6 @@")
            .replace(" four", " vier");
        let mut next = DiffState::new(parse_diff(&rebased).unwrap_or_default(), Mode::Split);
        next.set_viewed(reviews(), Viewed::from([(review, seen)]), 20);
        let folded = hunks(&next);
        next.toggle_since_view(20);
        let narrowed = hunks(&next);

        assert_eq!(
            (folded, narrowed),
            (
                vec![(0, 0, true), (0, 1, false), (1, 0, false)],
                vec![(0, 1, false), (1, 0, false)],
            )
        );
    }

    fn code(path: &str, old: bool, lines: Option<(usize, usize)>) -> CodeRef {
        CodeRef {
            repo: String::new(),
            pr: None,
            path: path.to_owned(),
            old,
            lines: lines.map(|(start, end)| start..=end),
        }
    }

    #[rstest::rstest]
    #[case::added(code("a.rs", false, Some((2, 3))), Ok(Some((3, 4))))]
    #[case::removed(code("a.rs", true, Some((2, 2))), Ok(Some((3, 3))))]
    #[case::partly(code("a.rs", false, Some((22, 40))), Ok(Some((9, 9))))]
    #[case::file_alone(code("b.rs", false, None), Ok(None))]
    #[case::between_hunks(code("a.rs", false, Some((10, 12))), Err(Missed::Lines))]
    #[case::no_file(code("c.rs", false, Some((1, 1))), Err(Missed::File))]
    fn a_row_selects_its_lines_or_says_why_not(
        #[case] wanted: CodeRef,
        #[case] want: Result<Option<(usize, usize)>, Missed>,
    ) {
        let mut diff = state();

        let got = diff.show_code(&wanted, 20).map(|()| diff.selection());

        assert_eq!(got, want);
    }

    #[test]
    fn showing_code_opens_the_folded_hunk_that_holds_it() {
        let mut diff = state();
        diff.toggle_fold(20);

        let got = diff.show_code(&code("a.rs", false, Some((2, 3))), 20);

        assert_eq!((got, diff.selection()), (Ok(()), Some((3, 4))));
    }

    #[test]
    fn a_cursor_move_drops_the_shown_lines_and_leaves_no_selection() {
        let mut diff = state();
        let got = diff.show_code(&code("a.rs", false, Some((2, 3))), 20);

        diff.move_cursor(Move::Down(1), 20);

        assert_eq!((got, diff.selection()), (Ok(()), None));
    }

    #[test]
    fn folding_a_file_header_folds_every_hunk_and_then_opens_them() {
        let mut diff = state();
        let open = diff.layout().len();

        diff.toggle_fold(20);
        let folded = diff.layout().len();
        diff.toggle_fold(20);

        assert!(folded < open, "{folded} of {open}");
        assert_eq!(diff.layout().len(), open);
    }

    #[test]
    fn a_minimap_bucket_takes_the_cursor_to_its_first_row() {
        let mut diff = state();
        let rows = diff.layout().len();

        diff.pick_minimap(1, 2, 20);

        assert_eq!(diff.cursor(), rows / 2);
    }

    #[test]
    fn an_item_row_goes_to_the_items_changed_line_on_its_side() {
        let mut diff = state();
        let focus = FileFocus {
            note: FileNote {
                path: "a.rs".to_owned(),
                hidden: false,
                reason: None,
                same_as: None,
                hunks: Vec::new(),
                items: vec![
                    listed(ItemStatus::Added, 21),
                    listed(ItemStatus::Removed, 3),
                ],
                text: Vec::new(),
                source: None,
            },
            context: 3,
            relaxed_context: 3,
        };
        diff.set_focus(vec![Some(focus), None], 20);
        let rows_off = diff.layout().len();
        diff.toggle_item_names(20);
        assert_eq!(
            diff.layout().len(),
            rows_off + 2,
            "listed only once asked for"
        );

        // Rows 1 and 2 are the two items, under the file header at row 0.
        let got: Vec<Option<(usize, Option<usize>)>> = [1, 2]
            .into_iter()
            .map(|row| {
                diff.pick_row(row, 20);
                assert!(diff.goto_item(20), "row {row}");
                diff.cursor_target()
            })
            .collect();

        assert_eq!(got, vec![Some((0, Some(21))), Some((0, Some(3)))]);
    }

    #[test]
    fn an_item_that_only_lost_a_line_goes_to_that_line() {
        let text =
            "diff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1,3 +1,2 @@\n a\n-b\n c\n";
        let mut diff = DiffState::new(parse_diff(text).unwrap_or_default(), Mode::Inline);
        let focus = FileFocus {
            note: FileNote {
                path: "c.rs".to_owned(),
                hidden: false,
                reason: None,
                same_as: None,
                hunks: Vec::new(),
                items: vec![ItemNote {
                    end: 2,
                    ..listed(ItemStatus::Changed, 1)
                }],
                text: Vec::new(),
                source: None,
            },
            context: 3,
            relaxed_context: 3,
        };
        diff.set_focus(vec![Some(focus)], 20);
        diff.toggle_item_names(20);
        diff.pick_row(1, 20);

        assert!(diff.goto_item(20));
        assert_eq!(diff.cursor_target(), Some((0, Some(2))));
    }

    #[test]
    fn the_cursor_target_is_the_file_and_the_line_to_open() {
        // (cursor row, file, line): a file header has no line; a pair stands on its added line; a lone removed
        // line gives its old number.
        let cases = [
            (0, 0, None),
            (1, 0, Some(1)),
            (2, 0, Some(1)),
            (3, 0, Some(2)),
            (8, 0, Some(21)),
            (12, 1, Some(1)),
        ];
        for (row, file, line) in cases {
            let mut diff = state();
            diff.move_cursor(Move::Down(row), 20);
            assert_eq!(diff.cursor_target(), Some((file, line)), "row {row}");
        }
    }

    fn after(step: Move, height: usize) -> (usize, usize) {
        let mut diff = state();
        diff.move_cursor(step, height);
        (diff.top(), diff.cursor())
    }

    #[test]
    fn rows_of_the_fixture() {
        assert_eq!(state().layout().len(), 14);
    }

    #[test]
    fn cursor_moves_clamp_and_window_follows() {
        let cases = [
            (Move::Down(3), 5, (0, 3)),
            (Move::Down(5), 5, (1, 5)),
            (Move::Down(99), 5, (9, 13)),
            (Move::Up(4), 5, (0, 0)),
        ];
        for (step, height, want) in cases {
            assert_eq!(after(step, height), want, "{step:?} in {height}");
        }
    }

    #[test]
    fn scroll_keeps_cursor_in_window_and_stops_at_end() {
        let mut diff = state();
        diff.scroll(Move::Down(4), 5);
        assert_eq!((diff.top(), diff.cursor()), (4, 4));
        diff.scroll(Move::Down(99), 5);
        assert_eq!((diff.top(), diff.cursor()), (9, 9));
        diff.scroll(Move::Up(99), 5);
        assert_eq!((diff.top(), diff.cursor()), (0, 4));
    }

    #[test]
    fn a_wrapped_line_counts_every_visual_line_when_the_cursor_and_wheel_move() {
        let long = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,3 @@\n+abcdefghij\n+b\n+c\n";
        let mut diff = DiffState::new(parse_diff(long).unwrap_or_default(), Mode::Inline);
        diff.set_columns(
            Some(Columns {
                line: 4,
                half: 4,
                words: 4,
                note: 4,
            }),
            4,
        );
        let mut seen = vec![(diff.lines(2), 0)];
        diff.move_cursor(Move::Down(2), 4);
        seen.push((diff.top(), diff.cursor()));
        diff.move_cursor(Move::Down(2), 4);
        seen.push((diff.top(), diff.cursor()));
        diff.scroll(Move::Up(9), 4);
        seen.push((diff.top(), diff.cursor()));

        assert_eq!(seen, vec![(3, 0), (1, 2), (3, 4), (0, 1)]);
    }

    #[test]
    fn page_overlaps_one_row() {
        let mut diff = state();
        diff.page(Move::Down(1), 5);
        assert_eq!(diff.cursor(), 4);
        diff.page(Move::Down(1), 5);
        assert_eq!((diff.top(), diff.cursor()), (4, 8));
        diff.page(Move::Up(2), 5);
        assert_eq!(diff.cursor(), 0);
    }

    #[test]
    fn hunk_jumps_stop_at_the_ends() {
        let mut diff = state();
        let mut seen = Vec::new();
        while diff.next_hunk(5) {
            seen.push(diff.cursor());
        }
        assert_eq!(seen, vec![1, 7, 11]);
        let mut back = Vec::new();
        while diff.prev_hunk(5) {
            back.push(diff.cursor());
        }
        assert_eq!(back, vec![7, 1]);
    }

    #[test]
    fn file_jumps_and_current_file() {
        let mut diff = state();
        assert!(diff.next_file(5));
        assert_eq!((diff.cursor(), diff.current_file()), (10, Some(1)));
        assert!(!diff.next_file(5));
        diff.move_cursor(Move::Down(2), 5);
        assert!(diff.prev_file(5));
        assert_eq!(diff.cursor(), 10);
        assert!(diff.prev_file(5));
        assert_eq!(diff.cursor(), 0);
        assert!(!diff.prev_file(5));
        assert!(!diff.goto_file(7, 5));
    }

    #[test]
    fn mode_change_keeps_the_cursor_line() {
        let mut diff = state();
        diff.move_cursor(Move::Down(5), 5); // the pair of "extra"
        diff.set_mode(Mode::Inline, 5);
        // inline: 0 file, 1 hunk, 2 ctx, 3 -two, 4 -three, 5 +TWO, 6 +THREE, 7 +extra
        assert_eq!(diff.cursor(), 7);
        diff.set_mode(Mode::Split, 5);
        assert_eq!(diff.cursor(), 5);
    }

    #[test]
    fn fold_hides_hunk_rows_and_cursor_lands_on_header() {
        let mut diff = state();
        diff.move_cursor(Move::Down(4), 20);
        diff.toggle_fold(20);
        assert_eq!((diff.layout().len(), diff.cursor()), (9, 1));
        diff.toggle_fold(20);
        assert_eq!((diff.layout().len(), diff.cursor()), (14, 1));
        diff.fold_all(20);
        assert_eq!(diff.layout().len(), 5);
        diff.expand_all(20);
        assert_eq!(diff.layout().len(), 14);
    }

    #[test]
    fn selection_copies_unified_lines() {
        let mut diff = state();
        diff.move_cursor(Move::Down(2), 20);
        diff.toggle_selection();
        diff.move_cursor(Move::Down(2), 20);
        assert_eq!(diff.selection(), Some((2, 4)));
        assert_eq!(diff.selected_text(), " one\n-two\n+TWO\n-three\n+THREE\n");
        diff.toggle_selection();
        assert_eq!(diff.selected_text(), "-three\n+THREE\n");
    }

    #[test]
    fn copy_includes_headers_and_inline_rows() {
        let mut diff = state();
        diff.toggle_selection();
        diff.move_cursor(Move::Down(2), 20);
        assert_eq!(diff.selected_text(), "--- a.rs\n@@ -1,5 +1,6 @@\n one\n");
        diff.set_mode(Mode::Inline, 20);
        diff.move_cursor(Move::Down(1), 20);
        diff.toggle_selection();
        diff.move_cursor(Move::Down(3), 20);
        assert_eq!(diff.selected_text(), "-two\n-three\n+TWO\n+THREE\n");
    }

    fn comment(diff: &mut DiffState, side: Side, body: &str) {
        let mut draft = diff.draft_comment(side).expect("a line");
        draft.body = body.to_owned();
        diff.save_comment(draft);
    }

    #[test]
    fn a_change_of_layout_ends_the_selection() {
        let mut shown = state();
        shown.toggle_selection();
        shown.set_mode(Mode::Inline, 20);

        assert_eq!(shown.selection(), None);
    }

    #[test]
    fn comments_outlive_a_reload_and_leave_by_removal_or_as_outdated() {
        let mut diff = state();
        diff.move_cursor(Move::Down(3), 20);
        comment(&mut diff, Side::New, "why");
        let mut next = diff.replaced(Vec::new(), Vec::new());
        assert_eq!(
            (next.comments().items().len(), next.outdated_comments()),
            (1, 1)
        );
        next.drop_outdated_comments();
        assert_eq!(next.comments().items().len(), 0);
        assert!(diff.remove_comment());
        assert!(!diff.remove_comment());
    }

    #[test]
    fn comment_rows_go_with_a_removed_sent_or_renamed_comment() {
        type Change = fn(&mut DiffState);
        let changes: [(&str, Change); 3] = [
            ("removed", |diff| {
                diff.remove_comment();
            }),
            ("sent", |diff| {
                let sent = diff.comments().items().to_vec();
                diff.remove_sent_comments(&sent);
            }),
            ("renamed", |diff| {
                diff.set_repos(vec![RepoSection {
                    name: "app".to_owned(),
                    error: None,
                    files: 2,
                    head: None,
                    index: None,
                }]);
            }),
        ];
        for (name, change) in changes {
            let mut diff = state();
            diff.move_cursor(Move::Down(4), 20);
            comment(&mut diff, Side::New, "why");
            assert_eq!(diff.comment_rows(), [(4, 0)], "{name}");
            change(&mut diff);
            assert_eq!(diff.comment_rows(), [], "{name}");
        }
    }

    #[test]
    fn dropping_an_outdated_comment_renumbers_the_rows() {
        let mut diff = state();
        diff.move_cursor(Move::Down(4), 20);
        let mut gone = diff.draft_comment(Side::New).expect("a line");
        gone.path = "gone.rs".to_owned();
        gone.body = "old".to_owned();
        diff.save_comment(gone);
        comment(&mut diff, Side::New, "why");
        assert_eq!(diff.comment_rows(), [(4, 1)]);
        diff.drop_outdated_comments();
        assert_eq!(diff.comment_rows(), [(4, 0)]);
    }

    #[test]
    fn comments_sit_on_their_rows_and_fall_back_when_folded() {
        let mut diff = state();
        assert_eq!(diff.draft_comment(Side::New), None);
        diff.move_cursor(Move::Down(4), 20); // the pair three -> THREE
        comment(&mut diff, Side::New, "why");
        assert_eq!(diff.comment_rows(), vec![(4, 0)]);
        diff.set_mode(Mode::Inline, 20);
        assert_eq!(diff.comment_rows(), vec![(6, 0)]);
        diff.fold_all(20);
        assert_eq!(diff.comment_rows(), vec![(1, 0)]);
    }

    #[test]
    fn comment_on_the_removed_side_of_a_pair() {
        let mut diff = state();
        diff.move_cursor(Move::Down(4), 20); // the pair three -> THREE
        comment(&mut diff, Side::Old, "why drop it");
        let [only] = diff.comments().items() else {
            panic!("one comment");
        };
        assert_eq!((only.side, only.text.as_str()), (Side::Old, "three"));
        assert_eq!(diff.comment_rows(), vec![(4, 0)]);
    }

    #[test]
    fn a_word_diff_row_takes_comments_on_either_side_and_counts_both_words() {
        let mut diff = state();
        diff.set_mode(Mode::Words, 20);
        diff.move_cursor(Move::Down(4), 20); // the merged pair three -> THREE
        comment(&mut diff, Side::Old, "why drop it");
        comment(&mut diff, Side::New, "why add it");
        let got: Vec<(Side, &str)> = diff
            .comments()
            .items()
            .iter()
            .map(|held| (held.side, held.text.as_str()))
            .collect();
        assert_eq!(got, [(Side::Old, "three"), (Side::New, "THREE")]);
        // "threeTHREE" wraps twice at five columns; either side alone fits.
        diff.set_columns(
            Some(Columns {
                line: 5,
                half: 5,
                words: 5,
                note: 40,
            }),
            20,
        );
        assert_eq!(diff.lines(diff.cursor()), 2);
    }

    #[test]
    fn a_word_diff_row_is_as_tall_as_the_text_its_highlight_draws() {
        let text = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-123\n+124\n";
        let mut diff = DiffState::new(parse_diff(text).unwrap_or_default(), Mode::Words);
        let columns = Columns {
            line: 4,
            half: 4,
            words: 4,
            note: 40,
        };
        diff.set_columns(Some(columns), 20);
        // "1234" by character, "123124" by word.
        let by_character = diff.lines(2);
        diff.set_highlight(Highlight::Words, 20);

        assert_eq!((by_character, diff.lines(2)), (1, 2));
    }

    #[test]
    fn cursor_hunk_patch_is_the_hunk_under_the_cursor() {
        let mut diff = state();
        assert_eq!(diff.cursor_hunk_patch(), None);
        diff.move_cursor(Move::Down(8), 20);
        assert_eq!(
            diff.cursor_hunk_patch().as_deref(),
            Some(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -20,2 +21,2 @@\n-x\n+y\n z\n"
            )
        );
    }

    #[test]
    fn a_card_sits_under_its_line_and_takes_a_row_for_its_buttons() {
        let mark = HeldMark {
            repo: String::new(),
            stale: false,
            file: "a.rs".to_owned(),
            line: 22,
            severity: FindingSeverity::Nit,
            keep: true,
            summary: "s".to_owned(),
        };
        let card = Card {
            id: CardId::Finding(1),
            send: true,
            detail: vec!["why".to_owned()],
            selected: false,
        };
        let mut diff = state();
        diff.set_columns(
            Some(Columns {
                line: 80,
                half: 40,
                words: 80,
                note: 80,
            }),
            20,
        );
        diff.set_findings(Findings::with_cards(vec![(mark, card)]), 20);
        let rows: Vec<_> = (0..diff.layout().len())
            .filter_map(|at| diff.layout().row(at).map(|row| (at, *row)))
            .collect();
        let note = rows
            .iter()
            .find(|(_, row)| matches!(row, Row::Note { .. }))
            .map_or(0, |&(at, _)| at);
        let above = diff.layout().row(note.saturating_sub(1));

        assert_eq!(
            (
                matches!(
                    above,
                    Some(Row::Pair { .. } | Row::Added { .. } | Row::Context { .. })
                ),
                (note..note.saturating_add(3))
                    .map(|at| matches!(diff.layout().row(at), Some(&Row::Note { part, .. }) if part == at - note))
                    .collect::<Vec<_>>()
            ),
            (true, vec![true; 3])
        );
    }

    #[test]
    fn a_finding_adds_a_row_under_its_file_that_opens_at_its_line_and_keeps_the_cursor() {
        let mut diff = state();
        diff.move_cursor(Move::Down(4), 20); // the pair three -> THREE
        let held = vec![HeldMark {
            repo: String::new(),
            stale: false,
            file: "a.rs".to_owned(),
            line: 22,
            severity: FindingSeverity::Nit,
            keep: true,
            summary: "s".to_owned(),
        }];
        let findings = Findings::new(held);
        assert!(diff.set_findings(findings.clone(), 20));
        assert!(!diff.set_findings(findings, 20));
        assert_eq!((diff.layout().len(), diff.cursor()), (15, 5));
        diff.move_cursor(Move::Up(4), 20);
        assert_eq!(diff.cursor_target(), Some((0, Some(22))));
        assert_eq!(diff.cursor_hunk_patch(), None);
        diff.fold_all(20);
        assert_eq!((diff.layout().len(), diff.cursor()), (6, 1));
    }

    #[test]
    fn empty_diff_never_moves() {
        let mut diff = DiffState::new(Vec::new(), Mode::Split);
        diff.move_cursor(Move::Down(3), 5);
        diff.scroll(Move::Down(3), 5);
        assert!(!diff.next_hunk(5) && !diff.next_file(5));
        assert_eq!(
            (diff.top(), diff.cursor(), diff.current_file()),
            (0, 0, None)
        );
    }
}
