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
    if let Some(m) = IMPORT_QUOTED.captures(line).and_then(|c| c.get(1)) {
        return m.as_str().to_owned();
    }

    if let Some(m) = IMPORT_WORD.captures(line).and_then(|c| c.get(1)) {
        return m.as_str().to_owned();
    }
    let t = trim(line);

    t.strip_suffix(',').unwrap_or(t).to_owned()
}

fn is_signal(c: &Change) -> bool {
    c.noise.is_none()
}

/// A file prints in full when it is not noise and has a signal change, or has nothing line-based to say (binary, empty add).
pub fn show_file(f: &AnalyzedFile) -> bool {
    f.noise.is_none() && (f.binary || changes(f).any(is_signal) || f.hunks.is_empty())
}

fn unique(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for t in lines
        .iter()
        .filter(|l| !trim(l).is_empty())
        .map(|l| import_target(l))
    {
        if !out.contains(&t) {
            out.push(t);
        }
    }

    out
}

/// `⋯ imports +zod −lodash`: what a hidden block was, short enough to scan.
fn marker(c: &Change, kind: Noise) -> String {
    if kind == Noise::Imports {
        let gone = unique(&c.removed);
        let came = unique(&c.added);
        let net: Vec<String> = came
            .iter()
            .filter(|t| !gone.contains(t))
            .map(|t| format!("+{t}"))
            .chain(
                gone.iter()
                    .filter(|t| !came.contains(t))
                    .map(|t| format!("\u{2212}{t}")),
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
        c.note
            .as_ref()
            .map_or_else(String::new, |n| format!(" {n}")),
        c.added.len(),
        c.removed.len()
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

    for (i, p) in hunk.parts.iter().enumerate() {
        match p {
            Part::Context(lines) => out.extend(
                context_edges(lines, i, total, context)
                    .into_iter()
                    .map(|l| format!(" {}", strip_cr(l))),
            ),
            Part::Change(c) if c.silent => {}
            Part::Change(c) => {
                if let Some(kind) = c.noise {
                    out.push(format!("{DIM} {}{RESET}", marker(c, kind)));
                    continue;
                }
                out.extend(
                    c.removed
                        .iter()
                        .map(|l| format!("{RED}-{}{RESET}", strip_cr(l))),
                );
                out.extend(
                    c.added
                        .iter()
                        .map(|l| format!("{GREEN}+{}{RESET}", strip_cr(l))),
                );

                if c.layout > 0 {
                    out.push(format!("{DIM} \u{22ef} {}{RESET}", reflowed(c.layout)));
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
        .filter(|l| !trim(l).is_empty() && indent_of(l) > 0)
        .map(|l| indent_of(l))
        .min();
    let level = |l: &str| unit.map_or(0, |u| indent_of(l) / u);
    let is_comment = |t: &str| lang.comment.is_match(t) || (lang.block && is_star_line(t));
    let kept: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| {
            !trim(l).is_empty()
                && !imported.contains(i)
                && level(l) <= 1
                && !CLOSERS_ONLY.is_match(l)
                && !is_comment(trim(l))
        })
        .map(|(_, l)| l.clone())
        .collect();

    if kept.is_empty() {
        lines.iter().take(max).cloned().collect()
    } else {
        kept.into_iter().take(max).collect()
    }
}

fn count_kinds<'a>(cs: impl IntoIterator<Item = &'a Change>) -> OrdMap<Noise, usize> {
    let mut kinds = OrdMap::default();

    for kind in cs.into_iter().filter(|c| !c.silent).filter_map(|c| c.noise) {
        kinds.bump(kind);
    }

    kinds
}

fn file_name(f: &AnalyzedFile) -> String {
    if f.status == FileStatus::Renamed {
        format!("{} \u{2192} {}", f.old_path, f.path)
    } else {
        f.path.clone()
    }
}

pub(crate) fn tally(kinds: &OrdMap<Noise, usize>) -> String {
    kinds
        .iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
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

    for f in files {
        let cs: Vec<&Change> = changes(f).collect();

        if let Some(kind) = f.noise {
            hidden.bump(kind);
            let (added, removed) = count_changed_lines(cs.iter().copied());
            let same = f
                .same_as
                .as_ref()
                .map_or_else(String::new, |s| format!(" of {s}"));
            let size = if added + removed > 0 {
                format!(" +{added} \u{2212}{removed}")
            } else {
                String::new()
            };
            collapsed.push(format!("  {}  {kind}{same}{size}", file_name(f)));
            continue;
        }

        for kind in cs.iter().filter(|c| !c.silent).filter_map(|c| c.noise) {
            hidden.bump(kind);
        }

        if !show_file(f) {
            if cs.iter().all(|c| c.silent) {
                continue; // nothing but silent blocks: not even a collapsed line
            }

            // nothing here but noise blocks; reported as one collapsed line
            collapsed.push(format!(
                "  {}  {}",
                file_name(f),
                tally(&count_kinds(cs.iter().copied()))
            ));
            continue;
        }
        shown_files += 1;
        shown_changes += cs.iter().filter(|c| is_signal(c)).count();

        let (shown_added, shown_removed) =
            count_changed_lines(cs.iter().copied().filter(|c| is_signal(c)));
        let tag = if f.repeats.is_empty() {
            match f.status {
                FileStatus::Modified => String::new(),
                FileStatus::Renamed => format!(
                    " (renamed from {}{})",
                    f.old_path,
                    f.similarity.map_or_else(String::new, |s| format!(", {s}%"))
                ),
                other => format!(" ({})", other.as_str()),
            }
        } else {
            format!(
                " (the same change in {} more file{}, listed below)",
                f.repeats.len(),
                plural(f.repeats.len())
            )
        };
        body.push(format!("{BOLD}\u{2500}\u{2500} {}{RESET}{DIM}{tag} {RESET}{GREEN}+{shown_added}{RESET} {RED}\u{2212}{shown_removed}{RESET}", f.path));

        if f.binary {
            body.push(format!("{DIM} binary file differs{RESET}"));
        }

        if matches!(f.status, FileStatus::Added | FileStatus::Deleted) {
            let added = f.status == FileStatus::Added;
            let (sign, color) = if added { ("+", GREEN) } else { ("-", RED) };
            let lines: Vec<String> = cs
                .iter()
                .flat_map(|c| {
                    if added {
                        c.added.clone()
                    } else {
                        c.removed.clone()
                    }
                })
                .collect();
            let outlined = outline(&lines, lexer::lang_of(&f.path), max_whole);
            body.extend(
                outlined
                    .iter()
                    .map(|l| format!("{color}{sign}{}{RESET}", strip_cr(l))),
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

        for h in &f.hunks {
            if h.parts
                .iter()
                .any(|p| matches!(p, Part::Change(c) if is_signal(c)))
            {
                body.extend(render_hunk(h, context));
            } else {
                for kind in h
                    .parts
                    .iter()
                    .filter_map(|p| {
                        if let Part::Change(c) = p {
                            Some(c)
                        } else {
                            None
                        }
                    })
                    .filter(|c| !c.silent)
                    .filter_map(|c| c.noise)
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
            .chain(collapsed.iter().map(|l| format!("{DIM}{l}{RESET}")))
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
pub fn side_rows(f: &AnalyzedFile, max_whole: usize, context: usize) -> Vec<SideRow> {
    let cs: Vec<&Change> = changes(f).collect();

    if let Some(kind) = f.noise {
        return vec![SideRow::Note(format!(
            "{kind}{} (hidden)",
            f.same_as
                .as_ref()
                .map_or_else(String::new, |s| format!(" of {s}"))
        ))];
    }

    if !show_file(f) {
        return if cs.iter().all(|c| c.silent) {
            Vec::new()
        } else {
            vec![SideRow::Note(format!(
                "{} (hidden)",
                tally(&count_kinds(cs.iter().copied()))
            ))]
        };
    }

    if f.binary {
        return vec![SideRow::Note("binary file differs".to_owned())];
    }

    if matches!(f.status, FileStatus::Added | FileStatus::Deleted) {
        let added = f.status == FileStatus::Added;
        let lines: Vec<String> = cs
            .iter()
            .flat_map(|c| {
                if added {
                    c.added.clone()
                } else {
                    c.removed.clone()
                }
            })
            .collect();
        let shown = outline(&lines, lexer::lang_of(&f.path), max_whole);
        let mut rows: Vec<SideRow> = shown
            .iter()
            .map(|t| {
                if added {
                    SideRow::Pair {
                        left: None,
                        right: Some(side(t, true)),
                    }
                } else {
                    SideRow::Pair {
                        left: Some(side(t, true)),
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

    for h in &f.hunks {
        if !h
            .parts
            .iter()
            .any(|p| matches!(p, Part::Change(c) if is_signal(c)))
        {
            for kind in h
                .parts
                .iter()
                .filter_map(|p| {
                    if let Part::Change(c) = p {
                        Some(c)
                    } else {
                        None
                    }
                })
                .filter(|c| !c.silent)
                .filter_map(|c| c.noise)
            {
                quiet.bump(kind);
            }
            continue;
        }
        rows.push(SideRow::Note(h.header.clone()));
        let total = h.parts.len();

        for (i, p) in h.parts.iter().enumerate() {
            match p {
                Part::Context(lines) => {
                    rows.extend(
                        context_edges(lines, i, total, context)
                            .into_iter()
                            .map(|l| SideRow::Pair {
                                left: Some(side(l, false)),
                                right: Some(side(l, false)),
                            }),
                    );
                }
                Part::Change(c) if c.silent => {}
                Part::Change(c) => {
                    if let Some(kind) = c.noise {
                        rows.push(SideRow::Note(marker(c, kind)));
                        continue;
                    }

                    for k in 0..c.removed.len().max(c.added.len()) {
                        rows.push(SideRow::Pair {
                            left: c.removed.get(k).map(|t| side(t, true)),
                            right: c.added.get(k).map(|t| side(t, true)),
                        });
                    }

                    if c.layout > 0 {
                        rows.push(SideRow::Note(format!("\u{22ef} {}", reflowed(c.layout))));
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
