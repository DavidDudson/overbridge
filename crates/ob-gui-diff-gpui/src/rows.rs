//! Pure: the element only maps these to colours and divs.

use ob_diff::{DiffLine, FileDiff, FileStatus, LineKind};
use ob_diffview::{
    Change, Highlight, HunkId, Layout, Mode, Row, Span, SpanCache, line_of, merge_spans,
};
use ob_gui_api::Colour;
use ob_gui_api::Token;
use ob_gui_diff::{
    Card, DiffState, FindingSeverity, Findings, HeldMark, HunkIndex, finding_text, item_label,
    line_breaks, risk_text, why_hidden, why_text,
};
use ob_proto::gui::ItemStatus;

use crate::syntax::Syntax;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub changed: bool,
    /// Set where a word-diff row mixes both sides; `None` takes its cell's.
    pub tone: Option<Tone>,
    pub token: Option<Token>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Context,
    Added,
    Removed,
    /// A word-diff row, holding both sides.
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flag {
    pub tier: FindingSeverity,
    pub keep: bool,
}

impl Flag {
    const fn of(held: &HeldMark) -> Self {
        Self {
            tier: held.severity,
            keep: held.keep,
        }
    }

    /// Filled for a finding that will be sent, hollow for one toggled off.
    #[must_use]
    pub const fn glyph(self) -> &'static str {
        if self.keep { "\u{25c6}" } else { "\u{25c7}" }
    }

    /// The tier's colour, muted when toggled off.
    #[must_use]
    pub const fn token(self) -> Token {
        if !self.keep {
            return Token::InkMuted;
        }
        match self.tier {
            FindingSeverity::ChangeRequested => Token::StatusFailed,
            FindingSeverity::Nit => Token::StatusAttention,
            FindingSeverity::Future | FindingSeverity::Unknown => Token::InkBright,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub number: usize,
    pub tone: Tone,
    pub segments: Vec<Segment>,
    pub finding: Option<Flag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenFile {
    pub path: String,
    pub why: String,
    pub added: usize,
    pub removed: usize,
    pub open: bool,
}

pub(crate) fn hidden_view(state: &DiffState, file: Option<usize>) -> Option<RowView> {
    let Some(at) = file else {
        return Some(RowView::Hidden { file: None });
    };
    let diff = state.files().get(at)?;
    let note = &state.focus().get(at)?.as_ref()?.note;
    let why = why_hidden(note);
    let count = |kind| {
        diff.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    };
    Some(RowView::Hidden {
        file: Some(HiddenFile {
            path: diff.path.clone(),
            why,
            added: count(LineKind::Added),
            removed: count(LineKind::Removed),
            open: state.is_open(at),
        }),
    })
}
pub(crate) fn why_view(state: &DiffState, file: usize) -> Option<RowView> {
    let note = &state.focus().get(file)?.as_ref()?.note;
    Some(RowView::Why {
        text: why_text(note),
    })
}

pub(crate) fn thread_view(state: &DiffState, thread: usize, part: usize) -> Option<RowView> {
    let lines = state.threads().lines(thread, state.thread_open(thread));
    Some(RowView::Thread {
        head: part == 0,
        resolved: state.threads().get(thread)?.resolved,
        text: lines.into_iter().nth(part)?,
    })
}

pub(crate) fn item_view(state: &DiffState, file: usize, item: usize) -> Option<RowView> {
    let item = state.item(file, item)?;
    Some(RowView::Item {
        status: item.status,
        text: item_label(item),
    })
}

/// The word a hunk header adds, and its colour.
pub(crate) const fn index_tag(index: HunkIndex) -> Option<(&'static str, Token)> {
    match index {
        HunkIndex::Unstaged => None,
        HunkIndex::Staged => Some(("staged", Token::StatusDone)),
        HunkIndex::Partial => Some(("partly staged", Token::StatusAttention)),
    }
}

/// Puts why the hunk matters between its line numbers and the signature, so a narrow pane does not clip it.
fn with_verdicts(header: &str, verdicts: &[String]) -> String {
    let labels = verdicts.iter().fold(String::new(), |labels, verdict| {
        labels + " [" + verdict + "]"
    });
    let at = header
        .match_indices("@@")
        .nth(1)
        .map_or(header.len(), |(at, mark)| at.saturating_add(mark.len()));

    header.split_at_checked(at).map_or_else(
        || format!("{header}{labels}"),
        |(lines, rest)| format!("{lines}{labels}{rest}"),
    )
}

/// A hunk header says what the index holds of it, and ends with the item the server named, in place of git's guess.
fn named_hunk(state: &DiffState, id: HunkId, view: RowView) -> RowView {
    let name = state
        .focus()
        .get(id.file)
        .filter(|_| state.item_names())
        .and_then(Option::as_ref)
        .and_then(|focus| focus.note.hunks.get(id.hunk)?.item.as_deref());
    let RowView::Hunk { header, folded, .. } = &view else {
        return view;
    };
    let index = state.hunk_index(id);
    let range = |name| {
        let end = header
            .match_indices("@@")
            .nth(1)
            .map_or(header.as_str(), |(at, mark)| {
                header
                    .get(..at.saturating_add(mark.len()))
                    .unwrap_or(header)
            });
        format!("{end} {name}")
    };
    let header = name.map_or_else(|| header.clone(), range);
    let header = if state.is_viewed(id) {
        format!("{header} \u{b7} \u{2713} viewed")
    } else {
        header
    };
    let header = match state.hunk_churn(id) {
        Some(why) => format!("{header} \u{b7} {}", hidden_tag(&why)),
        None => header,
    };
    let header = with_verdicts(&header, &state.hunk_verdicts(id));
    RowView::Hunk {
        header,
        folded: *folded,
        index,
    }
}

/// Adds to a header row what only the state knows: a hunk's item, and why either is churn.
pub(crate) fn annotated(state: &DiffState, row: &Row, view: RowView) -> RowView {
    if let Row::Hunk { id, .. } = *row {
        return named_hunk(state, id, view);
    }
    if let Row::File { file } = *row {
        return churned_file(state, file, view);
    }
    view
}

/// Says on a file header why the file is churn.
fn churned_file(state: &DiffState, file: usize, view: RowView) -> RowView {
    let Some(why) = state.file_churn(file) else {
        return view;
    };
    let RowView::File {
        folder,
        name,
        tag,
        added,
        removed,
        kept,
        off,
    } = view
    else {
        return view;
    };
    let why = hidden_tag(&why);
    RowView::File {
        folder,
        name,
        tag: Some(tag.map_or_else(|| why.clone(), |tag| format!("{tag}, {why}"))),
        added,
        removed,
        kept,
        off,
    }
}

fn hidden_tag(why: &str) -> String {
    if why.is_empty() {
        return "hidden".to_owned();
    }
    format!("hidden: {why}")
}

pub(crate) fn risk_view(state: &DiffState, index: usize) -> Option<RowView> {
    let risk = state.risks().get(index)?;
    Some(RowView::Risk {
        text: risk_text(risk),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowView {
    Why {
        text: String,
    },
    Risk {
        text: String,
    },
    /// What the file did to one function or type.
    Item {
        status: ItemStatus,
        text: String,
    },
    /// Lines the focused view left out.
    Gap {
        lines: usize,
        /// Why changes among them are hidden.
        why: Option<&'static str>,
    },
    Hidden {
        file: Option<HiddenFile>,
    },
    File {
        /// With its slash, led by the old path for a rename; empty at the repo top.
        folder: String,
        name: String,
        /// For an added, deleted or binary file.
        tag: Option<String>,
        added: usize,
        removed: usize,
        /// Findings that will be sent.
        kept: usize,
        /// Findings toggled off.
        off: usize,
    },
    /// Heads the findings on no file of the diff.
    Outside,
    Note {
        flag: Flag,
        /// Line, tier and summary.
        text: String,
        /// Set on the row of a card's buttons, which has no text.
        card: Option<Card>,
        /// The host's cursor is on its card.
        selected: bool,
    },
    /// A line of a card's detail.
    Detail {
        text: String,
        selected: bool,
    },
    Thread {
        head: bool,
        resolved: bool,
        text: String,
    },
    Hunk {
        header: String,
        folded: bool,
        /// Absent outside the uncommitted scope.
        index: Option<HunkIndex>,
    },
    /// Inline and word-diff modes; a word-diff pair has both numbers.
    Line {
        /// None for an added line.
        old: Option<usize>,
        /// None for a removed line.
        new: Option<usize>,
        cell: Cell,
    },
    /// Split mode; a side is empty when its block has fewer lines.
    Split {
        left: Option<Cell>,
        right: Option<Cell>,
    },
}

const fn tone_of(kind: LineKind) -> Tone {
    match kind {
        LineKind::Context => Tone::Context,
        LineKind::Added => Tone::Added,
        LineKind::Removed => Tone::Removed,
    }
}

fn plain(text: &str) -> Vec<Segment> {
    vec![Segment {
        text: text.to_owned(),
        changed: false,
        tone: None,
        token: None,
    }]
}

fn cut(text: &str, spans: &[Span]) -> Vec<Segment> {
    let segments: Vec<Segment> = spans
        .iter()
        .filter_map(|span| {
            Some(Segment {
                text: text.get(span.start..span.end)?.to_owned(),
                changed: span.changed,
                tone: None,
                token: None,
            })
        })
        .collect();
    if segments
        .iter()
        .map(|segment| segment.text.len())
        .sum::<usize>()
        == text.len()
    {
        segments
    } else {
        plain(text)
    }
}

/// `segments` cover the line from byte 0.
fn paint(segments: Vec<Segment>, colours: &[Colour]) -> Vec<Segment> {
    if colours.is_empty() {
        return segments;
    }
    let mut painted = Vec::new();
    let mut offset = 0_usize;
    for segment in segments {
        let end = offset.saturating_add(segment.text.len());
        let mut cuts: Vec<usize> = colours
            .iter()
            .flat_map(|colour| [colour.range.start, colour.range.end])
            .filter(|cut| *cut > offset && *cut < end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        cuts.push(end);
        let mut from = offset;
        for cut in cuts {
            let piece = segment
                .text
                .get(from.saturating_sub(offset)..cut.saturating_sub(offset));
            let token = colours
                .iter()
                .find(|colour| colour.range.start <= from && from < colour.range.end)
                .map(|colour| colour.token);
            match piece {
                Some(text) => painted.push(Segment {
                    text: text.to_owned(),
                    changed: segment.changed,
                    tone: segment.tone,
                    token,
                }),
                None => return plain_of(&painted, &segment),
            }
            from = cut;
        }
        offset = end;
    }
    painted
}

/// For a cut inside a character: the rest of the segment stays unpainted.
fn plain_of(done: &[Segment], rest: &Segment) -> Vec<Segment> {
    let mut all = done.to_vec();
    all.push(rest.clone());
    all
}

const fn cell(line: &DiffLine, segments: Vec<Segment>) -> Cell {
    Cell {
        number: line.no,
        tone: tone_of(line.kind),
        segments,
        finding: None,
    }
}

fn styled(
    files: &[FileDiff],
    id: HunkId,
    index: usize,
    segments_of: impl FnOnce(&DiffLine) -> Vec<Segment>,
    syntax: &mut Syntax,
) -> Option<Cell> {
    let line = line_of(files, id, index)?;
    let colours = syntax.line(files, id, index);
    Some(cell(line, paint(segments_of(line), colours)))
}

fn whole(files: &[FileDiff], id: HunkId, index: usize, syntax: &mut Syntax) -> Option<Cell> {
    styled(files, id, index, |line| plain(&line.text), syntax)
}

fn file_header(file: &FileDiff) -> RowView {
    let split = file.path.rfind('/').map_or(0, |at| at.saturating_add(1));
    let (directory, name) = file.path.split_at(split);
    let folder = if file.status == FileStatus::Renamed {
        format!("{} -> {directory}", file.old_path)
    } else {
        directory.to_owned()
    };
    let status = matches!(file.status, FileStatus::Added | FileStatus::Deleted)
        .then(|| file.status.as_str());
    let tags: Vec<&str> = status
        .into_iter()
        .chain(file.binary.then_some("binary"))
        .collect();
    let count = |kind| {
        file.hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.kind == kind)
            .count()
    };
    RowView::File {
        folder,
        name: name.to_owned(),
        tag: (!tags.is_empty()).then(|| tags.join(", ")),
        added: count(LineKind::Added),
        removed: count(LineKind::Removed),
        kept: 0,
        off: 0,
    }
}

/// `place` says where it is when no file header above does.
fn note(
    findings: &Findings,
    (at, part): (usize, usize),
    place: impl Fn(&HeldMark) -> String,
) -> Option<RowView> {
    let held = findings.get(at)?;
    let flag = Flag::of(held);
    let selected = findings.card(at).is_some_and(|card| card.selected);
    let Some(line) = part.checked_sub(1) else {
        return Some(RowView::Note {
            flag,
            text: format!("{} {}", flag.glyph(), finding_text(held, &place(held))),
            card: None,
            selected,
        });
    };
    let card = findings.card(at)?;
    Some(card.detail.get(line).map_or_else(
        || RowView::Note {
            flag,
            text: String::new(),
            card: Some(card.clone()),
            selected,
        },
        |text| RowView::Detail {
            text: text.clone(),
            selected,
        },
    ))
}

/// The visual lines of one cell, broken where the state counted them.
#[must_use]
pub(crate) fn wrap_segments(segments: &[Segment], columns: Option<usize>) -> Vec<Vec<Segment>> {
    let Some(columns) = columns else {
        return vec![segments.to_vec()];
    };
    let text: String = segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect();
    let mut breaks = line_breaks(&text, columns).peekable();
    let mut lines = vec![Vec::new()];
    let mut at = 0_usize;
    for segment in segments {
        let mut rest = segment.text.as_str();
        while !rest.is_empty() {
            let cut = breaks
                .peek()
                .map(|next| next.saturating_sub(at))
                .filter(|cut| *cut < rest.len());
            let Some(cut) = cut else {
                push(&mut lines, segment, rest);
                at = at.saturating_add(rest.len());
                break;
            };
            let (head, tail) = rest.split_at_checked(cut).unwrap_or((rest, ""));
            push(&mut lines, segment, head);
            lines.push(Vec::new());
            breaks.next();
            at = at.saturating_add(head.len());
            rest = tail;
        }
    }
    lines
}

fn push(lines: &mut [Vec<Segment>], like: &Segment, text: &str) {
    if let Some(line) = lines.last_mut().filter(|_| !text.is_empty()) {
        line.push(Segment {
            text: text.to_owned(),
            changed: like.changed,
            tone: like.tone,
            token: like.token,
        });
    }
}

/// On the file header or the new-side line.
fn flagged(mut view: RowView, file: usize, path: &str, findings: &Findings) -> RowView {
    let on = |cell: &mut Cell| {
        if cell.tone != Tone::Removed {
            cell.finding = findings.on_line(file, path, cell.number).map(Flag::of);
        }
    };
    match &mut view {
        RowView::File { kept, off, .. } => (*kept, *off) = findings.counts(file, path),
        RowView::Line { cell, .. }
        | RowView::Split {
            right: Some(cell), ..
        } => on(cell),
        RowView::Split { right: None, .. }
        | RowView::Hunk { .. }
        | RowView::Gap { .. }
        | RowView::Note { .. }
        | RowView::Detail { .. }
        | RowView::Thread { .. }
        | RowView::Hidden { .. }
        | RowView::Why { .. }
        | RowView::Risk { .. }
        | RowView::Item { .. }
        | RowView::Outside => {}
    }
    view
}

/// By character the line's colour marks only what changed, so the rest reads as an unchanged line.
fn marked(text: &str, spans: &[Span], highlight: Highlight) -> Vec<Segment> {
    let segments = cut(text, spans);
    match highlight {
        Highlight::Words => segments,
        Highlight::Characters => segments
            .into_iter()
            .map(|segment| Segment {
                tone: (!segment.changed).then_some(Tone::Context),
                ..segment
            })
            .collect(),
    }
}

/// Both cells of a removed and added line, each marked against the other.
fn pair(
    files: &[FileDiff],
    id: HunkId,
    sides: (usize, usize),
    highlight: Highlight,
    (cache, syntax): (&mut SpanCache, &mut Syntax),
) -> (Option<Cell>, Option<Cell>) {
    let (Some(old), Some(new)) = (line_of(files, id, sides.0), line_of(files, id, sides.1)) else {
        return (None, None);
    };
    let (old_spans, new_spans) = cache.pair(&old.text, &new.text, highlight);
    // Lines that differ in nothing drawn, such as by a final newline, are still coloured.
    let same = !old_spans.iter().chain(new_spans).any(|span| span.changed);
    let highlight = if same { Highlight::Words } else { highlight };
    let left = styled(
        files,
        id,
        sides.0,
        |line| marked(&line.text, old_spans, highlight),
        syntax,
    );
    let right = styled(
        files,
        id,
        sides.1,
        |line| marked(&line.text, new_spans, highlight),
        syntax,
    );
    (left, right)
}

/// A unified row's cell: by character it is marked against its partner line, else it is coloured whole.
fn unified(
    files: &[FileDiff],
    id: HunkId,
    index: usize,
    (layout, highlight): (&Layout, Highlight),
    (cache, syntax): (&mut SpanCache, &mut Syntax),
) -> Option<Cell> {
    let partnered = match highlight {
        Highlight::Characters => layout.partner(id, index),
        Highlight::Words => None,
    };
    let Some(other) = partnered else {
        return whole(files, id, index, syntax);
    };
    if line_of(files, id, index)?.kind == LineKind::Removed {
        pair(files, id, (index, other), highlight, (cache, syntax)).0
    } else {
        pair(files, id, (other, index), highlight, (cache, syntax)).1
    }
}

fn words(
    files: &[FileDiff],
    id: HunkId,
    sides: (usize, usize),
    highlight: Highlight,
    cache: &mut SpanCache,
) -> Option<RowView> {
    let old = line_of(files, id, sides.0)?;
    let new = line_of(files, id, sides.1)?;
    let (old_spans, new_spans) = cache.pair(&old.text, &new.text, highlight);
    let (text, pieces) = merge_spans(&old.text, &new.text, old_spans, new_spans);
    let segments = pieces
        .iter()
        .filter_map(|piece| {
            let tone = match piece.change {
                Change::Same => None,
                Change::Removed => Some(Tone::Removed),
                Change::Added => Some(Tone::Added),
            };
            Some(Segment {
                text: text.get(piece.start..piece.end)?.to_owned(),
                changed: tone.is_some(),
                tone,
                token: None,
            })
        })
        .collect();
    Some(RowView::Line {
        old: Some(old.no),
        new: Some(new.no),
        cell: Cell {
            tone: Tone::Changed,
            ..cell(new, segments)
        },
    })
}

/// `None` for a stale layout.
pub fn row_view(
    files: &[FileDiff],
    findings: &Findings,
    row: &Row,
    (layout, mode, highlight): (&Layout, Mode, Highlight),
    (cache, syntax): (&mut SpanCache, &mut Syntax),
) -> Option<RowView> {
    let file = match *row {
        Row::Note { note: at, part, .. } => {
            return note(findings, (at, part), |_| String::new());
        }
        Row::Hidden { .. }
        | Row::Why { .. }
        | Row::Risk { .. }
        | Row::Item { .. }
        | Row::Thread { .. } => {
            return None;
        }
        Row::Loose { note: None, .. } => return Some(RowView::Outside),
        Row::Loose {
            note: Some(at),
            part,
        } => {
            return note(findings, (at, part), |held| format!("{} ", held.file));
        }
        Row::File { file } => file,
        Row::Hunk { id, .. }
        | Row::Context { id, .. }
        | Row::Removed { id, .. }
        | Row::Added { id, .. }
        | Row::Gap { id, .. }
        | Row::Pair { id, .. } => id.file,
    };
    let path = files.get(file)?.path.as_str();
    let view = match *row {
        Row::Note { .. }
        | Row::Loose { .. }
        | Row::Hidden { .. }
        | Row::Why { .. }
        | Row::Risk { .. }
        | Row::Item { .. }
        | Row::Thread { .. } => return None,
        Row::File { file } => file_header(files.get(file)?),
        Row::Hunk { id, folded } => RowView::Hunk {
            header: files.get(id.file)?.hunks.get(id.hunk)?.header.clone(),
            folded,
            index: None,
        },
        Row::Gap { lines, .. } => RowView::Gap { lines, why: None },
        Row::Context { id, line, old } => {
            let new = whole(files, id, line, syntax)?;
            match mode {
                Mode::Inline | Mode::Words => RowView::Line {
                    old: Some(old),
                    new: Some(new.number),
                    cell: new,
                },
                Mode::Split => RowView::Split {
                    left: Some(Cell {
                        number: old,
                        ..new.clone()
                    }),
                    right: Some(new),
                },
            }
        }
        Row::Removed { id, line } => {
            let cell = unified(files, id, line, (layout, highlight), (cache, syntax))?;
            RowView::Line {
                old: Some(cell.number),
                new: None,
                cell,
            }
        }
        Row::Added { id, line } => {
            let cell = unified(files, id, line, (layout, highlight), (cache, syntax))?;
            RowView::Line {
                old: None,
                new: Some(cell.number),
                cell,
            }
        }
        Row::Pair {
            id,
            removed: Some(old),
            added: Some(new),
        } => match mode {
            Mode::Words => words(files, id, (old, new), highlight, cache)?,
            Mode::Split | Mode::Inline => {
                let (left, right) = pair(files, id, (old, new), highlight, (cache, syntax));
                RowView::Split { left, right }
            }
        },
        Row::Pair { id, removed, added } => RowView::Split {
            left: removed.and_then(|line| whole(files, id, line, syntax)),
            right: added.and_then(|line| whole(files, id, line, syntax)),
        },
    };
    Some(flagged(view, file, path, findings))
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use ob_diffview::Extras;
    use ob_diffview::Folds;
    use pretty_assertions::assert_eq;

    use ob_gui_diff::FileFocus;
    use ob_proto::gui::{FileNote, HunkNote};

    use super::*;

    const DIFF: &str = "diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,4 +1,4 @@
 one
-let two = 2;
+let three = 2;
 four
@@ -20,2 +20,2 @@
-x
+y
 z
";

    fn views(mode: Mode) -> Vec<RowView> {
        views_of(DIFF, mode, Highlight::Words)
    }

    fn views_of(diff: &str, mode: Mode, highlight: Highlight) -> Vec<RowView> {
        let files = parse_diff(diff).unwrap_or_default();
        let layout = Layout::build(&files, mode, &Folds::new());
        let mut cache = SpanCache::new(16);
        let mut syntax = Syntax::new(0, ob_syntax::Highlights::NONE);
        layout
            .window(0, layout.len())
            .iter()
            .filter_map(|row| {
                row_view(
                    &files,
                    &Findings::default(),
                    row,
                    (&layout, mode, highlight),
                    (&mut cache, &mut syntax),
                )
            })
            .collect()
    }

    #[test]
    fn a_split_pair_marks_the_changed_word_on_both_sides() {
        let rows = views(Mode::Split);
        let Some(RowView::Split {
            left: Some(left),
            right: Some(right),
        }) = rows.get(3).cloned()
        else {
            panic!("row 3 is not a full pair: {rows:?}");
        };
        let changed = |cell: &Cell| -> Vec<String> {
            cell.segments
                .iter()
                .filter(|segment| segment.changed)
                .map(|segment| segment.text.clone())
                .collect()
        };
        assert_eq!(
            (changed(&left), changed(&right), left.number, right.number),
            (vec!["two".to_owned()], vec!["three".to_owned()], 2, 2)
        );
        let joined = |cell: &Cell| {
            cell.segments
                .iter()
                .map(|segment| segment.text.as_str())
                .collect::<String>()
        };
        assert_eq!(
            (joined(&left), joined(&right)),
            ("let two = 2;".to_owned(), "let three = 2;".to_owned())
        );
    }

    #[test]
    fn a_word_diff_pair_is_one_row_with_the_old_and_new_word_marked() {
        let rows = views(Mode::Words);
        let Some(RowView::Line { old, new, cell }) = rows.get(3).cloned() else {
            panic!("row 3 is not one line: {rows:?}");
        };
        let segments: Vec<(&str, Option<Tone>)> = cell
            .segments
            .iter()
            .map(|segment| (segment.text.as_str(), segment.tone))
            .collect();
        assert_eq!(
            (old, new, segments),
            (
                Some(2),
                Some(2),
                vec![
                    ("let ", None),
                    ("two", Some(Tone::Removed)),
                    ("three", Some(Tone::Added)),
                    (" = 2;", None),
                ]
            )
        );
    }

    #[test]
    fn by_character_only_what_changed_takes_the_line_colour_in_every_layout() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-123\n+124\n";
        let cell = |cell: &Cell| -> Vec<(String, Tone)> {
            cell.segments
                .iter()
                .map(|segment| (segment.text.clone(), segment.tone.unwrap_or(cell.tone)))
                .collect()
        };
        let drawn = |mode| -> Vec<(String, Tone)> {
            views_of(diff, mode, Highlight::Characters)
                .iter()
                .flat_map(|row| match row {
                    RowView::Line { cell: one, .. } => cell(one),
                    RowView::Split { left, right } => {
                        left.iter().chain(right).flat_map(cell).collect()
                    }
                    RowView::Why { .. }
                    | RowView::Risk { .. }
                    | RowView::Item { .. }
                    | RowView::Gap { .. }
                    | RowView::Hidden { .. }
                    | RowView::File { .. }
                    | RowView::Outside
                    | RowView::Note { .. }
                    | RowView::Detail { .. }
                    | RowView::Thread { .. }
                    | RowView::Hunk { .. } => Vec::new(),
                })
                .collect()
        };
        let part = |text: &str, tone| (text.to_owned(), tone);
        let sides = vec![
            part("12", Tone::Context),
            part("3", Tone::Removed),
            part("12", Tone::Context),
            part("4", Tone::Added),
        ];
        assert_eq!(drawn(Mode::Inline), sides);
        assert_eq!(drawn(Mode::Split), sides);
        assert_eq!(
            drawn(Mode::Words),
            [
                part("12", Tone::Changed),
                part("3", Tone::Removed),
                part("4", Tone::Added),
            ]
        );
    }

    #[test]
    fn inline_rows_carry_the_number_of_the_side_they_belong_to() {
        let rows = views(Mode::Inline);
        let numbers: Vec<(Option<usize>, Option<usize>)> = rows
            .iter()
            .filter_map(|row| match row {
                RowView::Line { old, new, .. } => Some((*old, *new)),
                RowView::File { .. }
                | RowView::Gap { .. }
                | RowView::Hunk { .. }
                | RowView::Note { .. }
                | RowView::Detail { .. }
                | RowView::Outside
                | RowView::Thread { .. }
                | RowView::Split { .. }
                | RowView::Hidden { .. }
                | RowView::Why { .. }
                | RowView::Risk { .. }
                | RowView::Item { .. } => None,
            })
            .collect();
        assert_eq!(
            numbers,
            vec![
                (Some(1), Some(1)),
                (Some(2), None),
                (None, Some(2)),
                (Some(3), Some(3)),
                (Some(20), None),
                (None, Some(20)),
                (Some(21), Some(21)),
            ]
        );
    }

    #[test]
    fn a_file_header_splits_the_path_and_tags_the_status() {
        let cases = [
            (
                "diff --git a/src/a/b.rs b/src/a/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a/b.rs\n@@ -0,0 +1 @@\n+x\n",
                ("src/a/", "b.rs", Some("added"), 1, 0),
            ),
            (
                "diff --git a/old.rs b/src/new.rs\nsimilarity index 100%\nrename from old.rs\nrename to src/new.rs\n",
                ("old.rs -> src/", "new.rs", None, 0, 0),
            ),
        ];
        for (patch, expected) in cases {
            let header = parse_diff(patch)
                .unwrap_or_default()
                .first()
                .map(file_header);
            let Some(RowView::File {
                folder,
                name,
                tag,
                added,
                removed,
                ..
            }) = header
            else {
                panic!("no header for {patch}");
            };
            assert_eq!(
                (
                    folder.as_str(),
                    name.as_str(),
                    tag.as_deref(),
                    added,
                    removed
                ),
                expected
            );
        }
    }

    #[test]
    fn findings_show_on_the_header_in_a_note_and_on_the_new_side_of_their_line() {
        let files = parse_diff(DIFF).unwrap_or_default();
        let held = |line, severity, keep| HeldMark {
            repo: String::new(),
            stale: false,
            file: "a.rs".to_owned(),
            line,
            severity,
            keep,
            summary: "s".to_owned(),
        };
        let findings = Findings::new(vec![
            held(2, FindingSeverity::ChangeRequested, true),
            held(20, FindingSeverity::Nit, false),
        ]);
        let layout = Layout::build_noted(
            &files,
            Mode::Split,
            &Folds::new(),
            Extras {
                notes: &findings.notes(&files),
                loose: &findings.loose(&files),
                ..Extras::default()
            },
        );
        let (mut cache, mut syntax) = (
            SpanCache::new(16),
            Syntax::new(0, ob_syntax::Highlights::NONE),
        );
        let rows: Vec<RowView> = layout
            .window(0, layout.len())
            .iter()
            .filter_map(|row| {
                row_view(
                    &files,
                    &findings,
                    row,
                    (&layout, Mode::Split, Highlight::Words),
                    (&mut cache, &mut syntax),
                )
            })
            .collect();
        let counts = rows.iter().find_map(|row| {
            let RowView::File { kept, off, .. } = row else {
                return None;
            };
            Some((*kept, *off))
        });
        let notes: Vec<&str> = rows
            .iter()
            .filter_map(|row| match row {
                RowView::Note { text, .. } | RowView::Detail { text, .. } => Some(text.as_str()),
                RowView::File { .. }
                | RowView::Outside
                | RowView::Thread { .. }
                | RowView::Hunk { .. }
                | RowView::Line { .. }
                | RowView::Gap { .. }
                | RowView::Split { .. }
                | RowView::Hidden { .. }
                | RowView::Why { .. }
                | RowView::Risk { .. }
                | RowView::Item { .. } => None,
            })
            .collect();
        let marked: Vec<(usize, Flag, bool)> = rows
            .iter()
            .filter_map(|row| match row {
                RowView::Split { left, right } => right.as_ref().and_then(|cell| {
                    let old = left.as_ref().is_some_and(|cell| cell.finding.is_some());
                    cell.finding.map(|flag| (cell.number, flag, old))
                }),
                RowView::File { .. }
                | RowView::Note { .. }
                | RowView::Outside
                | RowView::Thread { .. }
                | RowView::Hunk { .. }
                | RowView::Line { .. }
                | RowView::Gap { .. }
                | RowView::Hidden { .. }
                | RowView::Why { .. }
                | RowView::Risk { .. }
                | RowView::Item { .. }
                | RowView::Detail { .. } => None,
            })
            .collect();
        let flag = |tier, keep| Flag { tier, keep };
        assert_eq!(
            (counts, notes, marked),
            (
                Some((1, 1)),
                vec!["\u{25c6} L2 change: s", "\u{25c7} L20 nit: s"],
                vec![
                    (2, flag(FindingSeverity::ChangeRequested, true), false),
                    (20, flag(FindingSeverity::Nit, false), false)
                ]
            )
        );
    }

    #[test]
    fn a_finding_takes_its_tier_colour_until_it_is_toggled_off() {
        let cases = [
            (
                FindingSeverity::ChangeRequested,
                true,
                "\u{25c6}",
                Token::StatusFailed,
            ),
            (
                FindingSeverity::Nit,
                true,
                "\u{25c6}",
                Token::StatusAttention,
            ),
            (FindingSeverity::Future, true, "\u{25c6}", Token::InkBright),
            (
                FindingSeverity::ChangeRequested,
                false,
                "\u{25c7}",
                Token::InkMuted,
            ),
        ];
        for (tier, keep, glyph, token) in cases {
            let flag = Flag { tier, keep };
            assert_eq!(
                (flag.glyph(), flag.token()),
                (glyph, token),
                "{tier:?} {keep}"
            );
        }
    }

    #[test]
    fn a_hunk_header_tags_only_what_the_index_holds() {
        let cases = [
            (HunkIndex::Unstaged, None),
            (HunkIndex::Staged, Some(("staged", Token::StatusDone))),
            (
                HunkIndex::Partial,
                Some(("partly staged", Token::StatusAttention)),
            ),
        ];
        for (index, expected) in cases {
            assert_eq!(index_tag(index), expected, "{index:?}");
        }
    }

    #[test]
    fn a_hunk_takes_the_servers_name_only_once_item_names_are_on() {
        let mut state = DiffState::new(parse_diff(DIFF).unwrap_or_default(), Mode::Split);
        let note = FileNote {
            path: "a.rs".to_owned(),
            hidden: false,
            reason: None,
            same_as: None,
            hunks: vec![HunkNote {
                blocks: Vec::new(),
                item: Some("main".to_owned()),
            }],
            items: Vec::new(),
            source: None,
            text: Vec::new(),
        };
        let focus = FileFocus {
            note,
            context: 3,
            relaxed_context: 3,
        };
        state.set_focus(vec![Some(focus)], 20);
        let header = |state: &DiffState| {
            let plain = views(Mode::Split).swap_remove(1);
            let RowView::Hunk { header, .. } =
                named_hunk(state, HunkId { file: 0, hunk: 0 }, plain)
            else {
                return String::new();
            };
            header
        };

        let off = header(&state);
        state.toggle_item_names(20);

        assert_eq!(
            (off.as_str(), header(&state).as_str()),
            ("@@ -1,4 +1,4 @@", "@@ -1,4 +1,4 @@ main")
        );
    }

    #[test]
    fn headers_name_the_file_and_the_hunk() {
        let rows = views(Mode::Split);
        assert_eq!(
            (rows.first().cloned(), rows.get(1).cloned()),
            (
                Some(RowView::File {
                    folder: String::new(),
                    name: "a.rs".to_owned(),
                    tag: None,
                    added: 2,
                    removed: 2,
                    kept: 0,
                    off: 0
                }),
                Some(RowView::Hunk {
                    header: "@@ -1,4 +1,4 @@".to_owned(),
                    folded: false,
                    index: None
                })
            )
        );
    }

    #[test]
    fn a_cell_wraps_across_its_segments_and_keeps_their_style() {
        let segment = |text: &str, changed| Segment {
            tone: None,
            text: text.to_owned(),
            changed,
            token: None,
        };

        assert_eq!(
            wrap_segments(&[segment("abc", false), segment("defghi", true)], Some(4)),
            vec![
                vec![segment("abc", false), segment("d", true)],
                vec![segment("efgh", true)],
                vec![segment("i", true)],
            ]
        );
    }
}
