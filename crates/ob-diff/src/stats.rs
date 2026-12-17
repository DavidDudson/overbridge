//! How much of the diff is left to read: files and changed lines before and after, and what hid the rest.

use crate::error::DiffError;
use crate::js::{OrdMap, round};
use crate::render::{show_file, tally};
use crate::types::{AnalyzedFile, Change, FocusOptions, Noise, changes};
use crate::{analyze, parse_diff};

/// A line count as a float; counts are far below 2^32.
fn count(lines: usize) -> f64 {
    f64::from(u32::try_from(lines).unwrap_or(u32::MAX))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HiddenStats {
    /// Files hidden whole (generated, new tests, renames, mode changes).
    pub files: usize,
    pub blocks: usize,
    pub lines: usize,
}

#[derive(Debug, Clone)]
#[expect(
    clippy::partial_pub_fields,
    reason = "the counts are plain data; `hidden` is kept behind its accessor"
)]
pub struct Stats {
    pub files: usize,
    /// Files with something left to read.
    pub review: usize,
    pub lines: usize,
    /// Changed lines in the files with something left to read, less the noise blocks inside them.
    pub review_lines: usize,
    hidden: OrdMap<Noise, HiddenStats>,
}

impl Stats {
    /// What hid the rest, per kind, in the order the kinds first appeared.
    #[must_use]
    pub fn hidden(&self) -> Vec<(Noise, HiddenStats)> {
        self.hidden
            .iter()
            .map(|(key, hunk)| (*key, *hunk))
            .collect()
    }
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
            hidden.update(kind, HiddenStats::default, |hunk| {
                hunk.files = hunk.files.saturating_add(1);
                hunk.lines = hunk.lines.saturating_add(name);
            });
            continue;
        }
        let layout = layout_count(cs.iter().copied());

        if layout > 0 {
            hidden.update(Noise::Format, HiddenStats::default, |hunk| {
                hunk.lines = hunk.lines.saturating_add(layout);
            });
        }

        for (ch, kind) in cs.iter().filter_map(|ch| ch.noise.map(|kind| (ch, kind))) {
            let name = line_count([*ch]);
            hidden.update(kind, HiddenStats::default, |hunk| {
                hunk.blocks = hunk.blocks.saturating_add(1);
                hunk.lines = hunk.lines.saturating_add(name);
            });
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
        hidden,
    }
}

fn pct(before: usize, after: usize) -> String {
    if before == 0 {
        return "-".to_owned();
    }

    format!(
        "{}%",
        round(100.0 * (count(after) - count(before)) / count(before))
    )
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

    for (kind, hunk) in text.hidden.iter() {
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
