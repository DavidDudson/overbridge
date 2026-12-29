//! Comments on an artifact's blocks: how a document splits, what is held for each artifact and what the agent is sent.

use std::collections::BTreeMap;

use ob_gui_api::{Key, Modifiers};
use ob_gui_diff::{Typed, flat_line, type_into};

const QUOTED_CHARS: usize = 400;

/// A workspace and an artifact id, which is unique only within it.
pub(crate) type Id = (String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Comment {
    /// The block's text, which finds it again after the document changes.
    pub(crate) quote: String,
    /// The block's place when written, to tell equal blocks apart.
    at: usize,
    pub(crate) body: String,
    pub(crate) sent: bool,
}

impl Comment {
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

#[derive(Debug)]
pub(crate) struct Draft {
    id: Id,
    pub(crate) quote: String,
    at: usize,
    pub(crate) body: String,
    /// The held comment rewritten; None for a new one.
    held: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pressed {
    Ignored,
    Changed,
    /// The comments of the artifact shown are to be sent.
    Send,
}

#[derive(Debug, Default)]
pub(crate) struct Comments {
    picking: bool,
    draft: Option<Draft>,
    held: BTreeMap<Id, Vec<Comment>>,
    /// What the one send in flight carries.
    sending: Option<(Id, Vec<Comment>)>,
}

impl Comments {
    pub(crate) const fn picking(&self) -> bool {
        self.picking
    }

    pub(crate) fn toggle_picking(&mut self) {
        self.picking = !self.picking;
        if !self.picking {
            self.keep();
        }
    }

    pub(crate) fn of(&self, id: &Id) -> &[Comment] {
        self.held.get(id).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn draft(&self, id: &Id) -> Option<&Draft> {
        self.draft.as_ref().filter(|draft| draft.id == *id)
    }

    pub(crate) fn unsent(&self, id: &Id) -> usize {
        self.of(id).iter().filter(|held| !held.sent).count()
    }

    pub(crate) const fn sending(&self) -> bool {
        self.sending.is_some()
    }

    /// Writes on `blocks[at]`, starting from the comment already on it.
    pub(crate) fn open(&mut self, id: &Id, blocks: &[&str], at: usize) {
        self.keep();
        let Some(&quote) = blocks.get(at) else {
            return;
        };
        let found = self
            .of(id)
            .iter()
            .enumerate()
            .find(|(_, held)| held.place(blocks) == Some(at));
        let held = found.map(|(index, _)| index);
        let body = found.map_or_else(String::new, |(_, held)| held.body.clone());
        self.draft = Some(Draft {
            id: id.clone(),
            quote: quote.to_owned(),
            at,
            body,
            held,
        });
    }

    /// Rewrites the comment at `index`, whether or not its block is still there.
    pub(crate) fn reopen(&mut self, id: &Id, index: usize) {
        let Some(wanted) = self.of(id).get(index).cloned() else {
            return;
        };
        if self
            .draft(id)
            .is_some_and(|draft| draft.held == Some(index))
        {
            return;
        }
        self.keep();
        let held = self.of(id).iter().position(|item| *item == wanted);
        if held.is_some() {
            self.draft = Some(Draft {
                id: id.clone(),
                quote: wanted.quote,
                at: wanted.at,
                body: wanted.body,
                held,
            });
        }
    }

    /// Keeps the draft; an emptied one removes the comment.
    pub(crate) fn keep(&mut self) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let body = draft.body.trim().to_owned();
        let held = self.held.entry(draft.id).or_default();
        match draft.held.filter(|index| *index < held.len()) {
            Some(index) if body.is_empty() => {
                held.remove(index);
            }
            Some(index) => {
                if let Some(item) = held.get_mut(index)
                    && item.body != body
                {
                    item.body = body;
                    item.sent = false;
                }
            }
            None if body.is_empty() => {}
            None => held.push(Comment {
                quote: draft.quote,
                at: draft.at,
                body,
                sent: false,
            }),
        }
    }

    /// A key while the artifact `id` is beside the agent.
    pub(crate) fn key(&mut self, id: &Id, key: &Key, text: Option<&str>) -> Pressed {
        let send = key.name == "enter" && key.modifiers == Modifiers::CTRL;
        let chord = key.modifiers.contains(Modifiers::CTRL)
            || key.modifiers.contains(Modifiers::ALT)
            || key.modifiers.contains(Modifiers::SUPER);
        if send {
            if self.draft(id).is_none() && self.unsent(id) == 0 {
                return Pressed::Ignored;
            }
            self.keep();
            return Pressed::Send;
        }
        if chord {
            return Pressed::Ignored;
        }
        if let Some(draft) = self.draft.as_mut().filter(|draft| draft.id == *id) {
            match type_into(&mut draft.body, &key.name, text) {
                Typed::Writing => {}
                Typed::Save => self.keep(),
                Typed::Cancel => self.draft = None,
            }
            return Pressed::Changed;
        }
        let plain = key.modifiers == Modifiers::NONE;
        if plain && (key.name == "c" || key.name == "escape" && self.picking) {
            self.toggle_picking();
            return Pressed::Changed;
        }

        Pressed::Ignored
    }

    /// The message for the unsent comments of `id`, which stay held until [`Self::settle`]. None while a send is in flight.
    pub(crate) fn send(&mut self, id: &Id, name: &str, blocks: &[&str]) -> Option<String> {
        if self.sending.is_some() {
            return None;
        }
        self.keep();
        let unsent: Vec<Comment> = self
            .of(id)
            .iter()
            .filter(|held| !held.sent)
            .cloned()
            .collect();
        if unsent.is_empty() {
            return None;
        }
        let asks: Vec<String> = unsent
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut quote: String = item.quote.chars().take(QUOTED_CHARS).collect();
                if quote.len() < item.quote.len() {
                    quote.push('…');
                }
                let gone = if item.place(blocks).is_none() {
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
        self.sending = Some((id.clone(), unsent));

        Some(flat_line(&format!(
            "The user's comments on the document {name}. The text in brackets is quoted from it. {}",
            asks.join(" ")
        )))
    }

    /// Marks what was sent, or keeps it unsent after a failure.
    pub(crate) fn settle(&mut self, accepted: bool) {
        let Some((id, sent)) = self.sending.take() else {
            return;
        };
        if !accepted {
            return;
        }
        for held in self.held.get_mut(&id).into_iter().flatten() {
            if sent.contains(held) {
                held.sent = true;
            }
        }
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
