//! The mini diff, its side-by-side rows and the marker that stands for a hidden block.

use crate::error::DiffError;
use crate::js::{OrdMap, indent_of, strip_cr, trim};
use crate::lexer::{self, Lang, is_star_line};
use crate::patterns::{Patterns, patterns};
use crate::types::{
    AnalyzedFile, AnalyzedHunk, Change, FileStatus, FocusOptions, Noise, Part, changes,
    count_changed_lines,
};
use crate::{analyze, parse_diff};

pub const MAX_WHOLE_FILE_LINES: usize = 20;

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const RED: &str = "\x1b[31m";
const GREEN: &str = "\x1b[32m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

const CONTEXT_LINES: usize = 2;
const MAX_TARGETS: usize = 4;

/// The module an import line names, else the line itself; used to say what an imports change added.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn import_target(line: &str) -> Result<String, DiffError> {
    Ok(target_of(patterns()?, line))
}

fn target_of(pred: &Patterns, line: &str) -> String {
    if let Some(msg) = pred.import_quoted.captures(line).and_then(|ch| ch.get(1)) {
        return msg.as_str().to_owned();
    }

    if let Some(msg) = pred.import_word.captures(line).and_then(|ch| ch.get(1)) {
        return msg.as_str().to_owned();
    }
    let ticket = trim(line);

    ticket.strip_suffix(',').unwrap_or(ticket).to_owned()
}

const fn is_signal(ch: &Change) -> bool {
    ch.noise.is_none()
}

/// A file prints in full when it is not noise and has a signal change, or has nothing line-based to say (binary, empty add).
pub fn show_file(file: &AnalyzedFile) -> bool {
    file.noise.is_none() && (file.binary || changes(file).any(is_signal) || file.hunks.is_empty())
}

fn unique(pred: &Patterns, lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for ticket in lines
        .iter()
        .filter(|label| !trim(label).is_empty())
        .map(|label| target_of(pred, label))
    {
        if !out.contains(&ticket) {
            out.push(ticket);
        }
    }

    out
}

/// `⋯ imports +zod −lodash`: what a hidden block was, short enough to scan.
fn marker(pred: &Patterns, ch: &Change, kind: Noise) -> String {
    if kind == Noise::Imports {
        let gone = unique(pred, &ch.removed);
        let came = unique(pred, &ch.added);
        let net: Vec<String> = came
            .iter()
            .filter(|ticket| !gone.contains(ticket))
            .map(|ticket| format!("+{ticket}"))
            .chain(
                gone.iter()
                    .filter(|ticket| !came.contains(ticket))
                    .map(|ticket| format!("\u{2212}{ticket}")),
            )
            .collect();

        if net.is_empty() {
            return format!("\u{22ef} {kind} reordered");
        }
        let shown = net
            .iter()
            .take(MAX_TARGETS)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        let more = if net.len() > MAX_TARGETS {
            format!(" +{} more", net.len().saturating_sub(MAX_TARGETS))
        } else {
            String::new()
        };

        return format!("\u{22ef} {kind} {shown}{more}");
    }

    format!(
        "\u{22ef} {kind}{} +{} \u{2212}{}",
        ch.note
            .as_ref()
            .map_or_else(String::new, |num| format!(" {num}")),
        ch.added.len(),
        ch.removed.len()
    )
}

/// The context lines kept beside a change: the head of every part after the first, the tail of every part before the last.
fn context_edges(lines: &[String], index: usize, total: usize, context: usize) -> Vec<&String> {
    let head: Vec<&String> = if index > 0 {
        lines.iter().take(context).collect()
    } else {
        Vec::new()
    };
    let tail: Vec<&String> = if index.saturating_add(1) < total {
        lines
            .iter()
            .skip(head.len().max(lines.len().saturating_sub(context)))
            .collect()
    } else {
        Vec::new()
    };

    head.into_iter().chain(tail).collect()
}

fn reflowed(layout: usize) -> String {
    format!(
        "{} {layout} more line{} re-indented or reflowed",
        Noise::Format,
        if layout == 1 { "" } else { "s" }
    )
}

fn render_hunk(pred: &Patterns, hunk: &AnalyzedHunk, context: usize) -> Vec<String> {
    let mut out = vec![format!("{DIM}{}{RESET}", hunk.header)];
    let total = hunk.parts.len();

    for (idx, part) in hunk.parts.iter().enumerate() {
        match part {
            Part::Context(lines) => out.extend(
                context_edges(lines, idx, total, context)
                    .into_iter()
                    .map(|label| format!(" {}", strip_cr(label))),
            ),
            Part::Change(ch) if ch.silent => {}
            Part::Change(ch) => {
                if let Some(kind) = ch.noise {
                    out.push(format!("{DIM} {}{RESET}", marker(pred, ch, kind)));
                    continue;
                }
                out.extend(
                    ch.removed
                        .iter()
                        .map(|label| format!("{RED}-{}{RESET}", strip_cr(label))),
                );
                out.extend(
                    ch.added
                        .iter()
                        .map(|label| format!("{GREEN}+{}{RESET}", strip_cr(label))),
                );

                if ch.layout > 0 {
                    out.push(format!("{DIM} \u{22ef} {}{RESET}", reflowed(ch.layout)));
                }
            }
        }
    }

    out
}

/// A whole file in at most `max` lines: the top two nesting levels, without imports, comments, closers or blank
/// lines (declarations, class members, test titles, top keys). A file that fits is returned as is.
fn outline(pred: &Patterns, lines: &[String], lang: &Lang, max: usize) -> Vec<String> {
    if lines.len() <= max {
        return lines.to_vec();
    }
    let imported = lexer::import_rows(pred, lines, lang);
    let unit = lines
        .iter()
        .filter(|label| !trim(label).is_empty() && indent_of(label) > 0)
        .map(|label| indent_of(label))
        .min();
    let level = |label: &str| {
        unit.and_then(|user| indent_of(label).checked_div(user))
            .unwrap_or(0)
    };
    let is_comment = |ticket: &str| {
        lang.comment(pred).is_match(ticket) || (lang.block && is_star_line(pred, ticket))
    };
    let kept: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(idx, label)| {
            !trim(label).is_empty()
                && !imported.contains(idx)
                && level(label) <= 1
                && !pred.closers_only.is_match(label)
                && !is_comment(trim(label))
        })
        .map(|(_, label)| label.clone())
        .collect();

    if kept.is_empty() {
        lines.iter().take(max).cloned().collect()
    } else {
        kept.into_iter().take(max).collect()
    }
}

fn count_kinds<'a>(cs: impl IntoIterator<Item = &'a Change>) -> OrdMap<Noise, usize> {
    let mut kinds = OrdMap::default();

    for kind in cs
        .into_iter()
        .filter(|ch| !ch.silent)
        .filter_map(|ch| ch.noise)
    {
        kinds.bump(kind);
    }

    kinds
}

fn file_name(file: &AnalyzedFile) -> String {
    if file.status == FileStatus::Renamed {
        format!("{} \u{2192} {}", file.old_path, file.path)
    } else {
        file.path.clone()
    }
}

pub(crate) fn tally(kinds: &OrdMap<Noise, usize>) -> String {
    kinds
        .iter()
        .map(|(key, num)| format!("{key} {num}"))
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

const fn plural(num: usize) -> &'static str {
    if num == 1 { "" } else { "s" }
}

/// An added or deleted file as one outlined block (the whole file, or an outline of it), ended by a blank line.
fn render_whole_file(
    pred: &Patterns,
    file: &AnalyzedFile,
    cs: &[&Change],
    max_whole: usize,
) -> Vec<String> {
    let added = file.status == FileStatus::Added;
    let (sign, color) = if added { ("+", GREEN) } else { ("-", RED) };
    let lines: Vec<String> = cs
        .iter()
        .flat_map(|ch| {
            if added {
                ch.added.clone()
            } else {
                ch.removed.clone()
            }
        })
        .collect();
    let outlined = outline(pred, &lines, lexer::lang_of(&file.path), max_whole);
    let mut out: Vec<String> = outlined
        .iter()
        .map(|label| format!("{color}{sign}{}{RESET}", strip_cr(label)))
        .collect();

    if lines.len() > outlined.len() {
        let suffix = if lines.len() > max_whole {
            " (outline)"
        } else {
            ""
        };
        out.push(format!(
            "{DIM} \u{22ef} {} more lines{suffix}{RESET}",
            lines.len().saturating_sub(outlined.len())
        ));
    }
    out.push(String::new());

    out
}

/// Counts the noise kind of every non-silent change block of `handle`.
fn bump_quiet(quiet: &mut OrdMap<Noise, usize>, handle: &AnalyzedHunk) {
    let kinds = handle
        .parts
        .iter()
        .filter_map(|pred| {
            if let Part::Change(ch) = pred {
                Some(ch)
            } else {
                None
            }
        })
        .filter(|ch| !ch.silent)
        .filter_map(|ch| ch.noise);

    for kind in kinds {
        quiet.bump(kind);
    }
}

/// The mini diff: files with real changes first, then one line per file that was all noise.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn render_focused(files: &[AnalyzedFile], options: &FocusOptions) -> Result<String, DiffError> {
    Ok(render_in(patterns()?, files, options))
}

#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one pass over the files in the order of the original, so the two stay comparable"
)]
fn render_in(pred: &Patterns, files: &[AnalyzedFile], options: &FocusOptions) -> String {
    if files.is_empty() {
        return String::new();
    }
    let max_whole = options.max_whole_file_lines.unwrap_or(MAX_WHOLE_FILE_LINES);
    let context = options.context.unwrap_or(CONTEXT_LINES);
    let mut hidden: OrdMap<Noise, usize> = OrdMap::default();
    let mut body: Vec<String> = Vec::new();
    let mut collapsed: Vec<String> = Vec::new();
    let mut shown_files = 0_usize;
    let mut shown_changes = 0_usize;

    for file in files {
        let cs: Vec<&Change> = changes(file).collect();

        if let Some(kind) = file.noise {
            hidden.bump(kind);
            let (added, removed) = count_changed_lines(cs.iter().copied());
            let same = file
                .same_as
                .as_ref()
                .map_or_else(String::new, |state| format!(" of {state}"));
            let size = if added > 0 || removed > 0 {
                format!(" +{added} \u{2212}{removed}")
            } else {
                String::new()
            };
            collapsed.push(format!("  {}  {kind}{same}{size}", file_name(file)));
            continue;
        }

        for kind in cs.iter().filter(|ch| !ch.silent).filter_map(|ch| ch.noise) {
            hidden.bump(kind);
        }

        if !show_file(file) {
            if cs.iter().all(|ch| ch.silent) {
                continue; // nothing but silent blocks: not even a collapsed line
            }

            // nothing here but noise blocks; reported as one collapsed line
            collapsed.push(format!(
                "  {}  {}",
                file_name(file),
                tally(&count_kinds(cs.iter().copied()))
            ));
            continue;
        }
        shown_files = shown_files.saturating_add(1);
        shown_changes = shown_changes.saturating_add(cs.iter().filter(|ch| is_signal(ch)).count());

        let (shown_added, shown_removed) =
            count_changed_lines(cs.iter().copied().filter(|ch| is_signal(ch)));
        let tag = if file.repeats.is_empty() {
            match file.status {
                FileStatus::Modified => String::new(),
                FileStatus::Renamed => format!(
                    " (renamed from {}{})",
                    file.old_path,
                    file.similarity
                        .map_or_else(String::new, |state| format!(", {state}%"))
                ),
                other @ (FileStatus::Added | FileStatus::Deleted) => {
                    format!(" ({})", other.as_str())
                }
            }
        } else {
            format!(
                " (the same change in {} more file{}, listed below)",
                file.repeats.len(),
                plural(file.repeats.len())
            )
        };
        body.push(format!("{BOLD}\u{2500}\u{2500} {}{RESET}{DIM}{tag} {RESET}{GREEN}+{shown_added}{RESET} {RED}\u{2212}{shown_removed}{RESET}", file.path));

        if file.binary {
            body.push(format!("{DIM} binary file differs{RESET}"));
        }

        if matches!(file.status, FileStatus::Added | FileStatus::Deleted) {
            body.extend(render_whole_file(pred, file, &cs, max_whole));
            continue;
        }
        let mut quiet: OrdMap<Noise, usize> = OrdMap::default();

        for handle in &file.hunks {
            if handle
                .parts
                .iter()
                .any(|pred| matches!(pred, Part::Change(ch) if is_signal(ch)))
            {
                body.extend(render_hunk(pred, handle, context));
            } else {
                bump_quiet(&mut quiet, handle);
            }
        }

        if quiet.len() > 0 {
            body.push(format!(
                "{DIM} \u{22ef} also hidden: {}{RESET}",
                tally(&quiet)
            ));
        }
        body.push(String::new());
    }
    let hidden_note = if hidden.len() > 0 {
        format!("{DIM} \u{b7} hidden: {}{RESET}", tally(&hidden))
    } else {
        String::new()
    };
    let summary = format!(
        "{BOLD}focused diff{RESET} {CYAN}{shown_files} of {} file{}, {shown_changes} change{}{RESET}{hidden_note}",
        files.len(),
        plural(files.len()),
        plural(shown_changes)
    );
    let tail: Vec<String> = if collapsed.is_empty() {
        Vec::new()
    } else {
        std::iter::once(format!("{DIM}collapsed{RESET}"))
            .chain(collapsed.iter().map(|label| format!("{DIM}{label}{RESET}")))
            .chain(std::iter::once(String::new()))
            .collect()
    };

    std::iter::once(summary)
        .chain(std::iter::once(String::new()))
        .chain(body)
        .chain(tail)
        .collect::<Vec<_>>()
        .join("\n")
}

/// One side of a side-by-side row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideText {
    pub text: String,
    /// True for a removed line on the left or an added line on the right; false for context.
    pub changed: bool,
}

/// One row of a side-by-side view: a full-width note, or the old line on the left and the new one on the right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SideRow {
    Note(String),
    Pair {
        left: Option<SideText>,
        right: Option<SideText>,
    },
}

fn side(text: &str, changed: bool) -> SideText {
    SideText {
        text: strip_cr(text).to_owned(),
        changed,
    }
}

/// One file as side-by-side rows with the same cuts as `render_focused`.
///
/// Noise blocks become one-line notes, context is trimmed to the context length beside a change, a removed run sits
/// beside the added run that replaced it, and a new or deleted file is outlined down one side. A file with nothing
/// worth reading is a single note.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn side_rows(
    file: &AnalyzedFile,
    max_whole: usize,
    context: usize,
) -> Result<Vec<SideRow>, DiffError> {
    Ok(side_rows_in(patterns()?, file, max_whole, context))
}

/// The rows of a file that shows nothing line by line, when it is one.
fn hidden_file_rows(file: &AnalyzedFile, cs: &[&Change]) -> Option<Vec<SideRow>> {
    if let Some(kind) = file.noise {
        return Some(vec![SideRow::Note(format!(
            "{kind}{} (hidden)",
            file.same_as
                .as_ref()
                .map_or_else(String::new, |state| format!(" of {state}"))
        ))]);
    }

    if !show_file(file) {
        return Some(if cs.iter().all(|ch| ch.silent) {
            Vec::new()
        } else {
            vec![SideRow::Note(format!(
                "{} (hidden)",
                tally(&count_kinds(cs.iter().copied()))
            ))]
        });
    }

    if file.binary {
        return Some(vec![SideRow::Note("binary file differs".to_owned())]);
    }

    None
}

/// One line of a new or deleted file, down the right or the left side.
fn whole_side_row(added: bool, text: &str) -> SideRow {
    if added {
        SideRow::Pair {
            left: None,
            right: Some(side(text, true)),
        }
    } else {
        SideRow::Pair {
            left: Some(side(text, true)),
            right: None,
        }
    }
}

/// A new or deleted file outlined down one side.
fn whole_file_rows(
    pred: &Patterns,
    file: &AnalyzedFile,
    cs: &[&Change],
    max_whole: usize,
) -> Vec<SideRow> {
    let added = file.status == FileStatus::Added;
    let lines: Vec<String> = cs
        .iter()
        .flat_map(|ch| {
            if added {
                ch.added.clone()
            } else {
                ch.removed.clone()
            }
        })
        .collect();
    let shown = outline(pred, &lines, lexer::lang_of(&file.path), max_whole);
    let mut rows: Vec<SideRow> = shown
        .iter()
        .map(|ticket| whole_side_row(added, ticket))
        .collect();

    if lines.len() > shown.len() {
        rows.push(SideRow::Note(format!(
            "\u{22ef} {} more lines",
            lines.len().saturating_sub(shown.len())
        )));
    }

    rows
}

const fn change_of(part: &Part) -> Option<&Change> {
    if let Part::Change(ch) = part {
        Some(ch)
    } else {
        None
    }
}

/// The rows of one change block: a note for noise, else its lines side by side.
fn change_rows(pred: &Patterns, ch: &Change) -> Vec<SideRow> {
    if let Some(kind) = ch.noise {
        return vec![SideRow::Note(marker(pred, ch, kind))];
    }

    let mut rows: Vec<SideRow> = (0..ch.removed.len().max(ch.added.len()))
        .map(|key| SideRow::Pair {
            left: ch.removed.get(key).map(|ticket| side(ticket, true)),
            right: ch.added.get(key).map(|ticket| side(ticket, true)),
        })
        .collect();

    if ch.layout > 0 {
        rows.push(SideRow::Note(format!("\u{22ef} {}", reflowed(ch.layout))));
    }

    rows
}

/// The rows of a hunk that has signal: its header, then its parts.
fn hunk_rows(pred: &Patterns, handle: &AnalyzedHunk, context: usize) -> Vec<SideRow> {
    let mut rows = vec![SideRow::Note(handle.header.clone())];
    let total = handle.parts.len();

    for (idx, part) in handle.parts.iter().enumerate() {
        match part {
            Part::Context(lines) => {
                rows.extend(
                    context_edges(lines, idx, total, context)
                        .into_iter()
                        .map(|label| SideRow::Pair {
                            left: Some(side(label, false)),
                            right: Some(side(label, false)),
                        }),
                );
            }
            Part::Change(ch) if ch.silent => {}
            Part::Change(ch) => rows.extend(change_rows(pred, ch)),
        }
    }

    rows
}

fn side_rows_in(
    pred: &Patterns,
    file: &AnalyzedFile,
    max_whole: usize,
    context: usize,
) -> Vec<SideRow> {
    let cs: Vec<&Change> = changes(file).collect();

    if let Some(rows) = hidden_file_rows(file, &cs) {
        return rows;
    }

    if matches!(file.status, FileStatus::Added | FileStatus::Deleted) {
        return whole_file_rows(pred, file, &cs, max_whole);
    }
    let mut rows = Vec::new();
    let mut quiet: OrdMap<Noise, usize> = OrdMap::default();

    for handle in &file.hunks {
        if handle
            .parts
            .iter()
            .any(|part| matches!(part, Part::Change(ch) if is_signal(ch)))
        {
            rows.extend(hunk_rows(pred, handle, context));
            continue;
        }

        for kind in handle
            .parts
            .iter()
            .filter_map(change_of)
            .filter(|ch| !ch.silent)
            .filter_map(|ch| ch.noise)
        {
            quiet.bump(kind);
        }
    }

    if quiet.len() > 0 {
        rows.push(SideRow::Note(format!(
            "\u{22ef} also hidden: {}",
            tally(&quiet)
        )));
    }

    rows
}

/// Unified diff text in, mini diff out.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn focused_diff(diff_text: &str, options: &FocusOptions) -> Result<String, DiffError> {
    render_focused(&analyze(&parse_diff(diff_text)?, options)?, options)
}
