//! Comments on an artifact's blocks: how a document splits, what a comment is on and what the agent is sent.

use ob_gui_api::{Key, Modifiers};
use ob_gui_diff::flat_line;

use crate::comment_set::CommentSet;

const QUOTED_CHARS: usize = 400;

/// A workspace and an artifact id, which is unique only within it.
pub(crate) type Id = (String, String);

pub(crate) type Comments = CommentSet<Id, Block>;

/// Whether `key` approves a waiting plan.
pub(crate) fn approves(key: &Key) -> bool {
    key.name == "y" && key.modifiers == Modifiers::NONE
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Block {
    /// The block's text, which finds it again after the document changes.
    pub(crate) quote: String,
    /// The block's place when written, to tell equal blocks apart.
    at: usize,
}

impl Block {
    /// The block it is on now, the nearest of those with its text.
    pub(crate) fn place(&self, blocks: &[&str]) -> Option<usize> {
        blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| **block == self.quote)
            .map(|(index, _)| index)
            .min_by_key(|index| index.abs_diff(self.at))
    }
}

impl CommentSet<Id, Block> {
    /// Writes on `blocks[at]`, starting from the comment already on it.
    pub(crate) fn open(&mut self, id: &Id, blocks: &[&str], at: usize) {
        let Some(&quote) = blocks.get(at) else {
            self.keep();
            return;
        };
        let block = Block {
            quote: quote.to_owned(),
            at,
        };
        self.write(id, block, |held| held.place(blocks) == Some(at));
    }

    /// The message for the unsent comments of `id`. None while a send is in flight.
    pub(crate) fn send(&mut self, id: &Id, name: &str, blocks: &[&str]) -> Option<String> {
        let asks: Vec<String> = self
            .start_send(id)?
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut quote: String = item.anchor.quote.chars().take(QUOTED_CHARS).collect();
                if quote.len() < item.anchor.quote.len() {
                    quote.push('…');
                }
                let gone = if item.anchor.place(blocks).is_none() {
                    " (no longer in the document)"
                } else {
                    ""
                };
                format!(
                    "({}){gone} [{quote}]: {}",
                    index.saturating_add(1),
                    item.body
                )
            })
            .collect();

        Some(flat_line(&format!(
            "The user's comments on the document {name}. The text in brackets is quoted from it. {}",
            asks.join(" ")
        )))
    }
}

fn is_item(line: &str) -> bool {
    let rest = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let numbered = rest.len() < line.len() && (rest.starts_with(". ") || rest.starts_with(") "));

    numbered || ["- ", "* ", "+ "].iter().any(|mark| line.starts_with(mark))
}

fn after_marker(line: &str) -> &str {
    line.split_once(' ').map_or(line, |(_, rest)| rest)
}

fn fence_of(line: &str) -> Option<(char, usize)> {
    let line = line.trim_start();
    let mark = line.chars().next().filter(|ch| matches!(ch, '`' | '~'))?;
    let run = line.chars().take_while(|ch| *ch == mark).count();

    // Backticks after a backtick run make it an inline code span.
    let span = mark == '`' && line.chars().skip(run).any(|ch| ch == '`');

    (run >= 3 && !span).then_some((mark, run))
}

/// The paragraphs, headings, top-level list items, tables and code fences of a markdown document.
pub(crate) fn blocks(text: &str) -> Vec<&str> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut open = false;
    let mut in_item = false;
    let mut offset: usize = 0;
    for raw in text.split_inclusive('\n') {
        let start = offset;
        offset = offset.saturating_add(raw.len());
        let line = raw.trim_end();
        let end = start.saturating_add(line.len());
        let indented = line.starts_with([' ', '\t']);
        if let Some((mark, run)) = fence {
            if let Some(last) = found.last_mut() {
                last.1 = end;
            }
            if fence_of(line).is_some_and(|(close, long)| close == mark && long >= run)
                && line.trim_start().trim_start_matches(mark).is_empty()
            {
                fence = None;
                open = false;
            }
            continue;
        }
        if line.is_empty() {
            open = false;
            continue;
        }
        let heading = line.starts_with('#');
        let item = is_item(line);
        let fenced = fence_of(if item { after_marker(line) } else { line });
        // An indented line after a blank one still belongs to the list item above it.
        let joins = !item && !heading && (open && fenced.is_none() || indented && in_item);
        match found.last_mut() {
            Some(last) if joins => last.1 = end,
            _ => {
                found.push((start, end));
                in_item = item;
            }
        }
        fence = fenced;
        open = !heading;
    }

    found
        .into_iter()
        .filter_map(|(start, end)| text.get(start..end))
        .collect()
}

#[cfg(test)]
#[path = "artifact_comments_tests.rs"]
mod tests;
