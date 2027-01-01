//! A thread as turns: one per user message, each summed up for its folded two lines.

use std::ops::Range;

use crate::transcript::{Block, Tool};

const EDITS: [&str; 3] = ["Edit", "Write", "MultiEdit"];

/// What a folded turn says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sum<'a> {
    /// The message that opened it; empty before the first one.
    pub asked: &'a str,
    /// The agent's last words in it.
    pub said: &'a str,
    pub calls: usize,
    pub failed: usize,
    pub added: u32,
    pub removed: u32,
}

/// The blocks of each turn, oldest first.
#[must_use]
pub fn turns(blocks: &[Block]) -> Vec<Range<usize>> {
    let starts: Vec<usize> = blocks
        .iter()
        .enumerate()
        .filter(|(index, block)| *index == 0 || matches!(block, Block::User { .. }))
        .map(|(index, _)| index)
        .collect();
    let ends = starts.iter().skip(1).copied().chain([blocks.len()]);

    starts
        .iter()
        .copied()
        .zip(ends)
        .map(|(from, to)| from..to)
        .collect()
}

/// A note on the conversation itself is never folded away.
#[must_use]
pub const fn stays_when_folded(block: &Block) -> bool {
    matches!(block, Block::Note { .. })
}

/// A script counts as one call, failed once when it or any call in it failed. Its edits count,
/// and so does an error of the agent's own.
#[must_use]
pub fn sum(turn: &[Block]) -> Sum<'_> {
    turn.iter().fold(Sum::default(), |sum, block| match block {
        Block::User { text } => Sum { asked: text, ..sum },
        Block::Assistant { text, .. } => Sum { said: text, ..sum },
        Block::Tool(tool) => {
            let (failed, added, removed) = tally(tool);
            Sum {
                calls: sum.calls.saturating_add(1),
                failed: sum.failed.saturating_add(usize::from(failed)),
                added: sum.added.saturating_add(added),
                removed: sum.removed.saturating_add(removed),
                ..sum
            }
        }
        Block::Error { .. } => Sum {
            failed: sum.failed.saturating_add(1),
            ..sum
        },
        Block::Thinking { .. } | Block::Note { .. } => sum,
    })
}

fn tally(tool: &Tool) -> (bool, u32, u32) {
    let (added, removed) = tool.changed.unwrap_or_default();
    let own = (tool.failed, added, removed);

    children(tool).map(tally).fold(own, |all, one| {
        (
            all.0 || one.0,
            all.1.saturating_add(one.1),
            all.2.saturating_add(one.2),
        )
    })
}

fn children(tool: &Tool) -> impl Iterator<Item = &Tool> {
    tool.children.iter().filter_map(|block| match block {
        Block::Tool(child) => Some(child.as_ref()),
        Block::User { .. }
        | Block::Assistant { .. }
        | Block::Thinking { .. }
        | Block::Error { .. }
        | Block::Note { .. } => None,
    })
}

/// Every call in tree order, each with whether it sits inside another.
fn calls(blocks: &[Block]) -> Vec<(&Tool, bool)> {
    fn walk(tool: &Tool, nested: bool) -> Vec<(&Tool, bool)> {
        std::iter::once((tool, nested))
            .chain(children(tool).flat_map(|child| walk(child, true)))
            .collect()
    }

    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Tool(tool) => Some(walk(tool, false)),
            Block::User { .. }
            | Block::Assistant { .. }
            | Block::Thinking { .. }
            | Block::Error { .. }
            | Block::Note { .. } => None,
        })
        .flatten()
        .collect()
}

/// The file an edit changed, and the line in it while no later edit can have moved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditAt<'a> {
    pub path: &'a str,
    pub line: Option<u32>,
}

/// `None` unless `id` is an edit that changed its file.
#[must_use]
pub fn edit_at<'a>(blocks: &'a [Block], id: &str) -> Option<EditAt<'a>> {
    let calls = calls(blocks);
    let at = calls.iter().position(|(tool, _)| tool.id == id)?;
    let (tool, _) = calls.get(at)?;
    if !EDITS.contains(&tool.name.as_str()) || tool.changed.is_none() {
        return None;
    }
    let path = tool.input.as_str();
    // A call inside another may have run after this one, wherever it sits in the tree.
    let moved = calls.iter().enumerate().any(|(index, (other, nested))| {
        index != at && (index > at || *nested) && other.input == path && other.changed.is_some()
    });

    Some(EditAt {
        path,
        line: tool.line.filter(|_| !moved),
    })
}

#[cfg(test)]
mod tests {
    use ob_chat::ChatEvent;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::transcript::Transcript;

    fn thread(events: &str) -> Transcript {
        let events: Vec<ChatEvent> = serde_json::from_str(events).expect("events");
        let mut transcript = Transcript::new();
        for event in events {
            transcript.apply(event);
        }

        transcript
    }

    #[test]
    fn only_the_conversations_notes_outlast_a_fold() {
        let thread = thread(
            r#"[
            {"type":"cleared"},
            {"type":"user","text":"hi"},
            {"type":"assistant","id":"a","text":"Hello."},
            {"type":"compacted"}
        ]"#,
        );

        assert_eq!(
            thread
                .blocks()
                .iter()
                .map(stays_when_folded)
                .collect::<Vec<_>>(),
            [true, false, false, true]
        );
    }

    #[test]
    fn a_turn_runs_to_the_next_message_and_counts_what_failed_and_changed() {
        let thread = thread(
            r#"[
            {"type":"assistant","id":"a","text":"Resumed."},
            {"type":"user","text":"fix it"},
            {"type":"tool-start","id":"r","name":"REPL"},
            {"type":"tool-start","id":"e","parent":"r","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"e","changed":[3,1]},
            {"type":"tool-start","id":"b","name":"Bash"},
            {"type":"tool-end","id":"b","failed":true},
            {"type":"tool-start","id":"s","name":"REPL"},
            {"type":"tool-start","id":"i","parent":"s","name":"Bash"},
            {"type":"tool-end","id":"i","failed":true},
            {"type":"tool-end","id":"s","failed":true},
            {"type":"error","text":"overloaded"},
            {"type":"assistant","id":"z","text":"Done."},
            {"type":"user","text":"thanks"}
        ]"#,
        );
        let blocks = thread.blocks();

        let ranges = turns(blocks);

        assert_eq!(ranges, [0..1, 1..7, 7..8]);
        assert_eq!(
            sum(&blocks[1..7]),
            Sum {
                asked: "fix it",
                said: "Done.",
                calls: 3,
                failed: 3,
                added: 3,
                removed: 1,
            }
        );
        assert_eq!(turns(&[]), Vec::<Range<usize>>::new());
    }

    #[test]
    fn an_edit_inside_an_earlier_script_holds_back_a_later_line() {
        let thread = thread(
            r#"[
            {"type":"tool-start","id":"r","name":"REPL"},
            {"type":"tool-start","id":"top","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"top","changed":[1,0],"line":7},
            {"type":"tool-start","id":"in","parent":"r","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"in","changed":[1,0],"line":2}
        ]"#,
        );

        let got = edit_at(thread.blocks(), "top").map(|at| at.line);

        assert_eq!(got, Some(None));
    }

    #[test]
    fn a_line_is_given_only_while_no_later_edit_of_the_file_moved_it() {
        let thread = thread(
            r#"[
            {"type":"tool-start","id":"one","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"one","changed":[1,0],"line":7},
            {"type":"tool-start","id":"other","name":"Edit","input":"/w/b.rs"},
            {"type":"detail","id":"other","changed":[1,0],"line":2},
            {"type":"tool-start","id":"two","name":"Write","input":"/w/a.rs"},
            {"type":"detail","id":"two","changed":[1,1],"line":9},
            {"type":"tool-start","id":"read","name":"Read","input":"/w/a.rs"}
        ]"#,
        );
        let blocks = thread.blocks();

        let got = ["one", "other", "two", "read", "nope"]
            .map(|id| edit_at(blocks, id).map(|at| (at.path, at.line)));

        assert_eq!(
            got,
            [
                Some(("/w/a.rs", None)),
                Some(("/w/b.rs", Some(2))),
                Some(("/w/a.rs", Some(9))),
                None,
                None,
            ]
        );
    }
}
