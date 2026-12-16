//! The mini diff, its side-by-side rows and the marker that stands for a hidden block.

use std::sync::LazyLock;

use regex::Regex;

use crate::js::{OrdMap, indent_of, strip_cr, trim};
use crate::lexer::{self, Lang, is_star_line};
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

#[expect(
    clippy::expect_used,
    reason = "literal patterns covered by the render tests"
)]
static IMPORT_QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"['"<]([^'">]+)['">]"#).expect("literal pattern compiles"));

#[expect(
    clippy::expect_used,
    reason = "literal patterns covered by the render tests"
)]
static IMPORT_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)(?:from|import|use|using|include)\s+([A-Za-z0-9_.:]+)")
        .expect("literal pattern compiles")
});

#[expect(
    clippy::expect_used,
    reason = "literal patterns covered by the render tests"
)]
static CLOSERS_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[)\]}>,;\s]+$").expect("literal pattern compiles"));

/// The module an import line names, else the line itself; used to say what an imports change added.
pub fn import_target(line: &str) -> String {
    if let Some(found) = IMPORT_QUOTED.captures(line).and_then(|ch| ch.get(1)) {
        return found.as_str().to_owned();
    }

    if let Some(found) = IMPORT_WORD.captures(line).and_then(|ch| ch.get(1)) {
        return found.as_str().to_owned();
    }
    let text = trim(line);

    text.strip_suffix(',').unwrap_or(text).to_owned()
}

fn is_signal(ch: &Change) -> bool {
    ch.noise.is_none()
}

/// A file prints in full when it is not noise and has a signal change, or has nothing line-based to say (binary, empty add).
pub fn show_file(file: &AnalyzedFile) -> bool {
    file.noise.is_none() && (file.binary || changes(file).any(is_signal) || file.hunks.is_empty())
}

fn unique(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for text in lines
        .iter()
        .filter(|line| !trim(line).is_empty())
        .map(|line| import_target(line))
    {
        if !out.contains(&text) {
            out.push(text);
        }
    }

    out
}

/// `⋯ imports +zod −lodash`: what a hidden block was, short enough to scan.
fn marker(ch: &Change, kind: Noise) -> String {
    if kind == Noise::Imports {
        let gone = unique(&ch.removed);
        let came = unique(&ch.added);
        let net: Vec<String> = came
            .iter()
            .filter(|text| !gone.contains(text))
            .map(|text| format!("+{text}"))
            .chain(
                gone.iter()
                    .filter(|text| !came.contains(text))
                    .map(|text| format!("\u{2212}{text}")),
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
            format!(" +{} more", net.len() - MAX_TARGETS)
        } else {
            String::new()
        };

        return format!("\u{22ef} {kind} {shown}{more}");
    }

    format!(
        "\u{22ef} {kind}{} +{} \u{2212}{}",
        ch.note
            .as_ref()
            .map_or_else(String::new, |name| format!(" {name}")),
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
    let tail: Vec<&String> = if index + 1 < total {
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

fn render_hunk(hunk: &AnalyzedHunk, context: usize) -> Vec<String> {
    let mut out = vec![format!("{DIM}{}{RESET}", hunk.header)];
    let total = hunk.parts.len();

    for (idx, path) in hunk.parts.iter().enumerate() {
        match path {
            Part::Context(lines) => out.extend(
                context_edges(lines, idx, total, context)
                    .into_iter()
                    .map(|line| format!(" {}", strip_cr(line))),
            ),
            Part::Change(ch) if ch.silent => {}
            Part::Change(ch) => {
                if let Some(kind) = ch.noise {
                    out.push(format!("{DIM} {}{RESET}", marker(ch, kind)));
                    continue;
                }
                out.extend(
                    ch.removed
                        .iter()
                        .map(|line| format!("{RED}-{}{RESET}", strip_cr(line))),
                );
                out.extend(
                    ch.added
                        .iter()
                        .map(|line| format!("{GREEN}+{}{RESET}", strip_cr(line))),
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
fn outline(lines: &[String], lang: &Lang, max: usize) -> Vec<String> {
    if lines.len() <= max {
        return lines.to_vec();
    }
    let imported = lexer::import_rows(lines, lang);
    let unit = lines
        .iter()
        .filter(|line| !trim(line).is_empty() && indent_of(line) > 0)
        .map(|line| indent_of(line))
        .min();
    let level = |line: &str| unit.map_or(0, |url| indent_of(line) / url);
    let is_comment = |text: &str| lang.comment.is_match(text) || (lang.block && is_star_line(text));
    let kept: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(idx, line)| {
            !trim(line).is_empty()
                && !imported.contains(idx)
                && level(line) <= 1
                && !CLOSERS_ONLY.is_match(line)
                && !is_comment(trim(line))
        })
        .map(|(_, line)| line.clone())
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
        .map(|(key, name)| format!("{key} {name}"))
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn plural(name: usize) -> &'static str {
    if name == 1 { "" } else { "s" }
}

/// The mini diff: files with real changes first, then one line per file that was all noise.
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one pass over the files in the order of the original, so the two stay comparable"
)]
pub fn render_focused(files: &[AnalyzedFile], options: &FocusOptions) -> String {
    if files.is_empty() {
        return String::new();
    }
    let max_whole = options.max_whole_file_lines.unwrap_or(MAX_WHOLE_FILE_LINES);
    let context = options.context.unwrap_or(CONTEXT_LINES);
    let mut hidden: OrdMap<Noise, usize> = OrdMap::default();
    let mut body: Vec<String> = Vec::new();
    let mut collapsed: Vec<String> = Vec::new();
    let mut shown_files = 0;
    let mut shown_changes = 0;

    for file in files {
        let cs: Vec<&Change> = changes(file).collect();

        if let Some(kind) = file.noise {
            hidden.bump(kind);
            let (added, removed) = count_changed_lines(cs.iter().copied());
            let same = file
                .same_as
                .as_ref()
                .map_or_else(String::new, |text| format!(" of {text}"));
            let size = if added + removed > 0 {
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
        shown_files += 1;
        shown_changes += cs.iter().filter(|ch| is_signal(ch)).count();

        let (shown_added, shown_removed) =
            count_changed_lines(cs.iter().copied().filter(|ch| is_signal(ch)));
        let tag = if file.repeats.is_empty() {
            match file.status {
                FileStatus::Modified => String::new(),
                FileStatus::Renamed => format!(
                    " (renamed from {}{})",
                    file.old_path,
                    file.similarity
                        .map_or_else(String::new, |text| format!(", {text}%"))
                ),
                other => format!(" ({})", other.as_str()),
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
            let outlined = outline(&lines, lexer::lang_of(&file.path), max_whole);
            body.extend(
                outlined
                    .iter()
                    .map(|line| format!("{color}{sign}{}{RESET}", strip_cr(line))),
            );

            if lines.len() > outlined.len() {
                let suffix = if lines.len() > max_whole {
                    " (outline)"
                } else {
                    ""
                };
                body.push(format!(
                    "{DIM} \u{22ef} {} more lines{suffix}{RESET}",
                    lines.len() - outlined.len()
                ));
            }
            body.push(String::new());
            continue;
        }
        let mut quiet: OrdMap<Noise, usize> = OrdMap::default();

        for hunk in &file.hunks {
            if hunk
                .parts
                .iter()
                .any(|part| matches!(part, Part::Change(ch) if is_signal(ch)))
            {
                body.extend(render_hunk(hunk, context));
            } else {
                for kind in hunk
                    .parts
                    .iter()
                    .filter_map(|part| {
                        if let Part::Change(ch) = part {
                            Some(ch)
                        } else {
                            None
                        }
                    })
                    .filter(|ch| !ch.silent)
                    .filter_map(|ch| ch.noise)
                {
                    quiet.bump(kind);
                }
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
            .chain(collapsed.iter().map(|line| format!("{DIM}{line}{RESET}")))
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

/// One file as side-by-side rows with the same cuts as `render_focused`: noise blocks become one-line notes, context is
/// trimmed to the context length beside a change, a removed run sits beside the added run that replaced it, and a new or
/// deleted file is outlined down one side. A file with nothing worth reading is a single note.
#[expect(
    clippy::too_many_lines,
    reason = "one pass in the order of the original, so the two stay comparable"
)]
pub fn side_rows(file: &AnalyzedFile, max_whole: usize, context: usize) -> Vec<SideRow> {
    let cs: Vec<&Change> = changes(file).collect();

    if let Some(kind) = file.noise {
        return vec![SideRow::Note(format!(
            "{kind}{} (hidden)",
            file.same_as
                .as_ref()
                .map_or_else(String::new, |text| format!(" of {text}"))
        ))];
    }

    if !show_file(file) {
        return if cs.iter().all(|ch| ch.silent) {
            Vec::new()
        } else {
            vec![SideRow::Note(format!(
                "{} (hidden)",
                tally(&count_kinds(cs.iter().copied()))
            ))]
        };
    }

    if file.binary {
        return vec![SideRow::Note("binary file differs".to_owned())];
    }

    if matches!(file.status, FileStatus::Added | FileStatus::Deleted) {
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
        let shown = outline(&lines, lexer::lang_of(&file.path), max_whole);
        let mut rows: Vec<SideRow> = shown
            .iter()
            .map(|tail| {
                if added {
                    SideRow::Pair {
                        left: None,
                        right: Some(side(tail, true)),
                    }
                } else {
                    SideRow::Pair {
                        left: Some(side(tail, true)),
                        right: None,
                    }
                }
            })
            .collect();

        if lines.len() > shown.len() {
            rows.push(SideRow::Note(format!(
                "\u{22ef} {} more lines",
                lines.len() - shown.len()
            )));
        }

        return rows;
    }
    let mut rows = Vec::new();
    let mut quiet: OrdMap<Noise, usize> = OrdMap::default();

    for hunk in &file.hunks {
        if !hunk
            .parts
            .iter()
            .any(|part| matches!(part, Part::Change(ch) if is_signal(ch)))
        {
            for kind in hunk
                .parts
                .iter()
                .filter_map(|part| {
                    if let Part::Change(ch) = part {
                        Some(ch)
                    } else {
                        None
                    }
                })
                .filter(|ch| !ch.silent)
                .filter_map(|ch| ch.noise)
            {
                quiet.bump(kind);
            }
            continue;
        }
        rows.push(SideRow::Note(hunk.header.clone()));
        let total = hunk.parts.len();

        for (idx, part) in hunk.parts.iter().enumerate() {
            match part {
                Part::Context(lines) => {
                    rows.extend(context_edges(lines, idx, total, context).into_iter().map(
                        |line| SideRow::Pair {
                            left: Some(side(line, false)),
                            right: Some(side(line, false)),
                        },
                    ));
                }
                Part::Change(ch) if ch.silent => {}
                Part::Change(ch) => {
                    if let Some(kind) = ch.noise {
                        rows.push(SideRow::Note(marker(ch, kind)));
                        continue;
                    }

                    for key in 0..ch.removed.len().max(ch.added.len()) {
                        rows.push(SideRow::Pair {
                            left: ch.removed.get(key).map(|tail| side(tail, true)),
                            right: ch.added.get(key).map(|tail| side(tail, true)),
                        });
                    }

                    if ch.layout > 0 {
                        rows.push(SideRow::Note(format!("\u{22ef} {}", reflowed(ch.layout))));
                    }
                }
            }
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
pub fn focused_diff(diff_text: &str, options: &FocusOptions) -> String {
    render_focused(&analyze(&parse_diff(diff_text), options), options)
}
