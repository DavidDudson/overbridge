//! Syntax colours for the lines of a hunk, from tree-sitter grammars. Pure: no window, so the tests need none.
//!
//! A hunk shows only part of a file, so each side of a hunk (the old lines and the new lines) is parsed as one
//! piece of text. That is exact inside the hunk and may misread a construct that opens above it.

use std::collections::HashMap;
use std::ops::Range;

use ob_diff::{FileDiff, LineKind};
use ob_diffview::HunkId;
use ob_gui_api::Token;
use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

/// The capture names the grammars' queries are matched against, and the colour slot of each, in step.
const CLASSES: [(&str, Token); 9] = [
    ("keyword", Token::SyntaxKeyword),
    ("string", Token::SyntaxString),
    ("escape", Token::SyntaxString),
    ("number", Token::SyntaxNumber),
    ("comment", Token::SyntaxComment),
    ("function", Token::SyntaxFunction),
    ("type", Token::SyntaxType),
    ("constant", Token::SyntaxConstant),
    ("attribute", Token::SyntaxAttribute),
];

/// A byte range of a line and its colour slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colour {
    /// Byte range inside the line.
    pub range: Range<usize>,
    /// The slot the range is drawn in.
    pub token: Token,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Old,
    New,
}

fn config(
    language: tree_sitter::Language,
    name: &str,
    highlights: &str,
    injections: &str,
) -> Option<HighlightConfiguration> {
    let mut config =
        HighlightConfiguration::new(language, name, highlights, injections, "").ok()?;
    let names: Vec<&str> = CLASSES.iter().map(|(name, _)| *name).collect();
    config.configure(&names);
    Some(config)
}

/// Highlights the lines of hunks and keeps the answers until the files change.
pub struct Syntax {
    engine: Highlighter,
    rust: Option<HighlightConfiguration>,
    json: Option<HighlightConfiguration>,
    max_bytes: usize,
    cache: HashMap<(HunkId, bool), Vec<Vec<Colour>>>,
}

impl std::fmt::Debug for Syntax {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Syntax")
            .field("max_bytes", &self.max_bytes)
            .field("cached", &self.cache.len())
            .finish_non_exhaustive()
    }
}

impl Syntax {
    /// A highlighter that skips a hunk side of more than `max_bytes`; zero turns highlighting off.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self {
            engine: Highlighter::new(),
            rust: config(
                tree_sitter_rust::LANGUAGE.into(),
                "rust",
                tree_sitter_rust::HIGHLIGHTS_QUERY,
                tree_sitter_rust::INJECTIONS_QUERY,
            ),
            json: config(
                tree_sitter_json::LANGUAGE.into(),
                "json",
                tree_sitter_json::HIGHLIGHTS_QUERY,
                "",
            ),
            max_bytes,
            cache: HashMap::new(),
        }
    }

    /// Forgets every answer: the files changed.
    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// The colours of line `index` of hunk `id`, empty when the language is unknown or the hunk is too big.
    pub fn line(&mut self, files: &[FileDiff], id: HunkId, index: usize) -> &[Colour] {
        let Some(kind) = files
            .get(id.file)
            .and_then(|file| file.hunks.get(id.hunk))
            .and_then(|hunk| hunk.lines.get(index))
            .map(|line| line.kind)
        else {
            return &[];
        };
        let new = kind != LineKind::Removed;
        if !self.cache.contains_key(&(id, new)) {
            let side = if new { Side::New } else { Side::Old };
            let lines = self.side(files, id, side);
            self.cache.insert((id, new), lines);
        }
        self.cache
            .get(&(id, new))
            .and_then(|lines| lines.get(index))
            .map_or(&[], Vec::as_slice)
    }

    fn side(&mut self, files: &[FileDiff], id: HunkId, side: Side) -> Vec<Vec<Colour>> {
        let Some(file) = files.get(id.file) else {
            return Vec::new();
        };
        let Some(hunk) = file.hunks.get(id.hunk) else {
            return Vec::new();
        };
        let mut lines: Vec<Vec<Colour>> = vec![Vec::new(); hunk.lines.len()];
        let config = match language_of(&file.path) {
            Some(Language::Rust) => self.rust.as_ref(),
            Some(Language::Json) => self.json.as_ref(),
            None => None,
        };
        let on_side = |kind: LineKind| match side {
            Side::Old => kind != LineKind::Added,
            Side::New => kind != LineKind::Removed,
        };
        let mut text = String::new();
        let mut starts: Vec<(usize, usize)> = Vec::new();
        for (index, line) in hunk.lines.iter().enumerate() {
            if on_side(line.kind) {
                starts.push((index, text.len()));
                text.push_str(&line.text);
                text.push('\n');
            }
        }
        let Some(config) = config.filter(|_| text.len() <= self.max_bytes) else {
            return lines;
        };
        for (range, token) in colours(&mut self.engine, config, &text) {
            spread(&mut lines, &starts, &text, range, token);
        }
        lines
    }
}

#[derive(Debug, Clone, Copy)]
enum Language {
    Rust,
    Json,
}

fn language_of(path: &str) -> Option<Language> {
    match path.rsplit_once('.')?.1 {
        "rs" => Some(Language::Rust),
        "json" => Some(Language::Json),
        _ => None,
    }
}

/// The innermost colour of each run of `text`, in order and not overlapping.
fn colours(
    engine: &mut Highlighter,
    config: &HighlightConfiguration,
    text: &str,
) -> Vec<(Range<usize>, Token)> {
    let Ok(events) = engine.highlight(config, text.as_bytes(), None, None, |_| None) else {
        return Vec::new();
    };
    let mut open: Vec<Token> = Vec::new();
    let mut found = Vec::new();
    for event in events.map_while(Result::ok) {
        match event {
            HighlightEvent::HighlightStart(class) => {
                if let Some((_, token)) = CLASSES.get(class.0) {
                    open.push(*token);
                }
            }
            HighlightEvent::HighlightEnd => {
                open.pop();
            }
            HighlightEvent::Source { start, end } => {
                if let Some(token) = open.last() {
                    found.push((start..end, *token));
                }
            }
        }
    }
    found
}

/// Cuts `range` of the side's text at line ends and files each piece under its hunk line.
fn spread(
    lines: &mut [Vec<Colour>],
    starts: &[(usize, usize)],
    text: &str,
    range: Range<usize>,
    token: Token,
) {
    for (position, (index, start)) in starts.iter().enumerate() {
        let end = starts
            .get(position.saturating_add(1))
            .map_or(text.len(), |(_, next)| *next);
        let from = range.start.max(*start);
        let to = range.end.min(end.saturating_sub(1));
        if from < to
            && let Some(slot) = lines.get_mut(*index)
        {
            slot.push(Colour {
                range: from.saturating_sub(*start)..to.saturating_sub(*start),
                token,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_diff::parse_diff;
    use pretty_assertions::assert_eq;

    use super::*;

    fn files(path: &str) -> Vec<FileDiff> {
        parse_diff(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,2 @@\n fn one() {{}}\n-let a = 1;\n+let b = \"x\"; // note\n"
        ))
        .unwrap_or_default()
    }

    fn id() -> HunkId {
        HunkId { file: 0, hunk: 0 }
    }

    #[test]
    fn rust_lines_get_keyword_string_and_comment_slots_per_side() {
        let files = files("a.rs");
        let mut syntax = Syntax::new(10_000);
        let context = syntax.line(&files, id(), 0).to_vec();
        let removed = syntax.line(&files, id(), 1).to_vec();
        let added = syntax.line(&files, id(), 2).to_vec();
        assert_eq!(
            (context.first().cloned(), removed.first().cloned()),
            (
                Some(Colour {
                    range: 0..2,
                    token: Token::SyntaxKeyword
                }),
                Some(Colour {
                    range: 0..3,
                    token: Token::SyntaxKeyword
                })
            )
        );
        let tokens: Vec<Token> = added.iter().map(|colour| colour.token).collect();
        assert_eq!(
            (
                tokens.contains(&Token::SyntaxString),
                tokens.last().copied()
            ),
            (true, Some(Token::SyntaxComment))
        );
    }

    #[test]
    fn unknown_languages_and_oversized_hunks_stay_plain() {
        let mut syntax = Syntax::new(10_000);
        let text = files("a.txt");
        let big = files("a.rs");
        let mut tiny = Syntax::new(4);
        assert_eq!(
            (
                syntax.line(&text, id(), 0).is_empty(),
                tiny.line(&big, id(), 0).is_empty()
            ),
            (true, true)
        );
    }
}
