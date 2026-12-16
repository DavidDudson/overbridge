//! How much of the diff is left to read: files and changed lines before and after, and what hid the rest.

use crate::js::{OrdMap, round};
use crate::render::{show_file, tally};
use crate::types::{AnalyzedFile, Change, FocusOptions, Noise, changes};
use crate::{analyze, parse_diff};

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
    pub fn hidden(&self) -> Vec<(Noise, HiddenStats)> {
        self.hidden.iter().map(|(k, h)| (*k, *h)).collect()
    }
}

fn line_count<'a>(cs: impl IntoIterator<Item = &'a Change>) -> usize {
    cs.into_iter()
        .map(|c| c.added.len() + c.removed.len())
        .sum()
}

fn layout_count<'a>(cs: impl IntoIterator<Item = &'a Change>) -> usize {
    cs.into_iter().map(|c| c.layout).sum()
}

/// How much of the diff is left to read.
pub fn stats_of(files: &[AnalyzedFile]) -> Stats {
    let mut hidden: OrdMap<Noise, HiddenStats> = OrdMap::default();
    let (mut review, mut lines, mut review_lines) = (0, 0, 0);

    for f in files {
        let cs: Vec<&Change> = changes(f).collect();
        lines += line_count(cs.iter().copied()) + layout_count(cs.iter().copied());

        if let Some(kind) = f.noise {
            let n = line_count(cs.iter().copied());
            hidden.update(kind, HiddenStats::default, |h| {
                h.files += 1;
                h.lines += n;
            });
            continue;
        }
        let layout = layout_count(cs.iter().copied());

        if layout > 0 {
            hidden.update(Noise::Format, HiddenStats::default, |h| h.lines += layout);
        }

        for c in &cs {
            if let Some(kind) = c.noise {
                let n = line_count([*c]);
                hidden.update(kind, HiddenStats::default, |h| {
                    h.blocks += 1;
                    h.lines += n;
                });
            }
        }

        if show_file(f) {
            review += 1;
            review_lines += line_count(cs.iter().copied().filter(|c| c.noise.is_none()));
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

#[allow(
    clippy::cast_precision_loss,
    reason = "line counts are far below f64's exact integer range"
)]
fn pct(before: usize, after: usize) -> String {
    if before == 0 {
        return "-".to_owned();
    }

    format!(
        "{}%",
        round(100.0 * (after as f64 - before as f64) / before as f64)
    )
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// `overbridge diff --focused --stats`: the numbers behind the mini diff.
pub fn render_stats(s: &Stats) -> String {
    let mut rows = vec![
        format!(
            "files  {} \u{2192} {}  ({})",
            s.files,
            s.review,
            pct(s.files, s.review)
        ),
        format!(
            "lines  {} \u{2192} {}  ({})",
            s.lines,
            s.review_lines,
            pct(s.lines, s.review_lines)
        ),
    ];

    for (kind, h) in s.hidden.iter() {
        let files = if h.files > 0 {
            format!("{} file{}, ", h.files, plural(h.files))
        } else {
            String::new()
        };
        let blocks = if h.blocks > 0 {
            format!("{} block{}, ", h.blocks, plural(h.blocks))
        } else {
            String::new()
        };
        rows.push(format!(
            "  {:<10} {files}{blocks}{} lines",
            kind.as_str(),
            h.lines
        ));
    }

    rows.join("\n")
}

/// The stats of a unified diff.
pub fn focused_stats(diff_text: &str, options: &FocusOptions) -> String {
    render_stats(&stats_of(&analyze(&parse_diff(diff_text), options)))
}

#[allow(
    dead_code,
    reason = "tally is shared with render; keeps the import used when stats grows a per-kind line"
)]
fn _tally_is_shared(k: &OrdMap<Noise, usize>) -> String {
    tally(k)
}
