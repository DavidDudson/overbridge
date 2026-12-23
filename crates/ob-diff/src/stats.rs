//! How much of the diff is left to read: files and changed lines before and after, and what hid the rest.

use crate::error::DiffError;
use crate::js::OrdMap;
use crate::render::{show_file, tally};
use crate::rules::changes_instructions;
use crate::types::{AnalyzedFile, Change, FocusOptions, Noise, changes};
use crate::{INSTRUCTIONS_NOTE, analyze, parse_diff};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HiddenStats {
    /// Files hidden whole (generated, new tests, renames, mode changes).
    pub files: usize,
    pub blocks: usize,
    pub lines: usize,
}

#[derive(Debug, Clone)]
pub struct Stats {
    pub files: usize,
    /// Files with something left to read.
    pub review: usize,
    pub lines: usize,
    /// Changed lines in the files with something left to read, less the noise blocks inside them.
    pub review_lines: usize,
    /// What hid the rest, per kind, in the order the kinds first appeared.
    pub hidden: Vec<(Noise, HiddenStats)>,
    /// The diff changes an agent instruction file.
    pub instructions: bool,
}

fn line_count<'a>(cs: impl IntoIterator<Item = &'a Change>) -> usize {
    cs.into_iter()
        .map(|ch| ch.added.len().saturating_add(ch.removed.len()))
        .sum()
}

fn layout_count<'a>(cs: impl IntoIterator<Item = &'a Change>) -> usize {
    cs.into_iter().map(|ch| ch.layout).sum()
}

/// How much of the diff is left to read.
#[must_use]
pub fn stats_of(files: &[AnalyzedFile]) -> Stats {
    let mut hidden: OrdMap<Noise, HiddenStats> = OrdMap::default();
    let (mut review, mut lines, mut review_lines) = (0_usize, 0_usize, 0_usize);

    for file in files {
        let cs: Vec<&Change> = changes(file).collect();
        lines = lines
            .saturating_add(line_count(cs.iter().copied()))
            .saturating_add(layout_count(cs.iter().copied()));

        if let Some(kind) = file.noise {
            let name = line_count(cs.iter().copied());
            let hunk = hidden.entry(kind).or_default();
            hunk.files = hunk.files.saturating_add(1);
            hunk.lines = hunk.lines.saturating_add(name);
            continue;
        }
        let layout = layout_count(cs.iter().copied());

        if layout > 0 {
            let hunk = hidden.entry(Noise::Format).or_default();
            hunk.lines = hunk.lines.saturating_add(layout);
        }

        for (ch, kind) in cs.iter().filter_map(|ch| ch.noise.map(|kind| (ch, kind))) {
            let name = line_count([*ch]);
            let hunk = hidden.entry(kind).or_default();
            hunk.blocks = hunk.blocks.saturating_add(1);
            hunk.lines = hunk.lines.saturating_add(name);
        }

        if show_file(file) {
            review = review.saturating_add(1);
            review_lines = review_lines.saturating_add(line_count(
                cs.iter().copied().filter(|ch| ch.noise.is_none()),
            ));
        }
    }

    Stats {
        files: files.len(),
        review,
        lines,
        review_lines,
        hidden: hidden.iter().map(|(key, hunk)| (*key, *hunk)).collect(),
        instructions: files.iter().any(changes_instructions),
    }
}

/// `Math.round(100 * (after - before) / before)`: halves round toward positive infinity.
fn pct(before: usize, after: usize) -> String {
    if before == 0 {
        return "-".to_owned();
    }

    let (before, after) = (wide(before), wide(after));

    format!(
        "{}%",
        200_i128
            .saturating_mul(after.saturating_sub(before))
            .saturating_add(before)
            .div_euclid(before.saturating_mul(2))
    )
}

fn wide(count: usize) -> i128 {
    i128::try_from(count).unwrap_or(i128::MAX / 400)
}

const fn plural(name: usize) -> &'static str {
    if name == 1 { "" } else { "s" }
}

/// `overbridge diff --focused --stats`: the numbers behind the mini diff.
#[must_use]
pub fn render_stats(text: &Stats) -> String {
    let mut rows = vec![
        format!(
            "files  {} \u{2192} {}  ({})",
            text.files,
            text.review,
            pct(text.files, text.review)
        ),
        format!(
            "lines  {} \u{2192} {}  ({})",
            text.lines,
            text.review_lines,
            pct(text.lines, text.review_lines)
        ),
    ];

    for (kind, hunk) in &text.hidden {
        let files = if hunk.files > 0 {
            format!("{} file{}, ", hunk.files, plural(hunk.files))
        } else {
            String::new()
        };
        let blocks = if hunk.blocks > 0 {
            format!("{} block{}, ", hunk.blocks, plural(hunk.blocks))
        } else {
            String::new()
        };
        rows.push(format!(
            "  {:<10} {files}{blocks}{} lines",
            kind.as_str(),
            hunk.lines
        ));
    }

    if text.instructions && !text.hidden.is_empty() {
        rows.push(format!("  {INSTRUCTIONS_NOTE}"));
    }

    rows.join("\n")
}

/// The stats of a unified diff.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn focused_stats(diff_text: &str, options: &FocusOptions) -> Result<String, DiffError> {
    Ok(render_stats(&stats_of(&analyze(
        &parse_diff(diff_text)?,
        options,
    )?)))
}

fn _tally_is_shared(key: &OrdMap<Noise, usize>) -> String {
    tally(key)
}
