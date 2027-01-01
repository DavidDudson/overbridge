//! Neighbouring calls of one kind share a row: edits together, reads and searches together.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::transcript::{Block, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Edit,
    Read,
}

impl Kind {
    fn of(block: &Block) -> Option<Self> {
        let Block::Tool(tool) = block else {
            return None;
        };
        match tool.name.as_str() {
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => Some(Self::Edit),
            "Read" | "Grep" | "Glob" => Some(Self::Read),
            _other => None,
        }
    }
}

/// What a shared row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub kind: Kind,
    /// The first call's id, which stays while the group grows.
    pub first: String,
    pub title: String,
    pub count: String,
    pub added: u32,
    pub removed: u32,
    pub failed: usize,
    pub running: bool,
}

/// Splits `blocks` into rows: a range with two calls or more of one kind is a group, any other
/// range is one block. Thoughts are not drawn, so they do not part two calls.
#[must_use]
pub fn rows(blocks: &[Block]) -> Vec<Range<usize>> {
    blocks
        .iter()
        .enumerate()
        .fold(
            Vec::new(),
            |mut rows: Vec<(Range<usize>, Option<Kind>)>, (at, block)| {
                let kind = Kind::of(block);
                let end = at.saturating_add(1);
                match rows.last_mut() {
                    Some((range, open))
                        if open.is_some()
                            && (kind == *open || matches!(block, Block::Thinking { .. })) =>
                    {
                        range.end = end;
                    }
                    _other => rows.push((at..end, kind)),
                }
                rows
            },
        )
        .into_iter()
        .map(|(range, _)| range)
        .collect()
}

/// `None` unless `row` holds two calls or more.
#[must_use]
pub fn group(row: &[Block]) -> Option<Group> {
    let calls: Vec<&Tool> = row
        .iter()
        .filter_map(|block| match block {
            Block::Tool(tool) => Some(tool.as_ref()),
            Block::User { .. }
            | Block::Assistant { .. }
            | Block::Thinking { .. }
            | Block::Error { .. }
            | Block::Note { .. } => None,
        })
        .collect();
    let (first, kind) = (calls.first()?, Kind::of(row.first()?)?);
    if calls.len() < 2 {
        return None;
    }
    let files: BTreeSet<&str> = calls.iter().map(|tool| tool.input.as_str()).collect();
    let files = counted(files.len(), "file");
    let (title, noun) = match kind {
        Kind::Edit => (format!("Edited {files}"), "edit"),
        Kind::Read if calls.iter().all(|tool| tool.name == "Read") => {
            (format!("Read {files}"), "read")
        }
        Kind::Read => ("Searched and read".to_owned(), "call"),
    };
    let (added, removed) = calls
        .iter()
        .filter_map(|tool| tool.changed)
        .fold((0_u32, 0_u32), |all, one| {
            (all.0.saturating_add(one.0), all.1.saturating_add(one.1))
        });

    Some(Group {
        kind,
        first: first.id.clone(),
        title,
        count: counted(calls.len(), noun),
        added,
        removed,
        failed: calls.iter().filter(|tool| tool.failed).count(),
        running: calls.iter().any(|tool| tool.output.is_none()),
    })
}

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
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
    fn four_edits_of_two_files_share_one_row_with_totals() {
        let thread = thread(
            r#"[
            {"type":"tool-start","id":"1","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"1","changed":[3,1]},
            {"type":"tool-end","id":"1"},
            {"type":"thinking","id":"t","text":"and"},
            {"type":"tool-start","id":"2","name":"Edit","input":"/w/b.rs"},
            {"type":"detail","id":"2","changed":[2,0]},
            {"type":"tool-end","id":"2"},
            {"type":"tool-start","id":"3","name":"Write","input":"/w/a.rs"},
            {"type":"tool-end","id":"3","failed":true},
            {"type":"tool-start","id":"4","name":"Edit","input":"/w/b.rs"},
            {"type":"detail","id":"4","changed":[1,4]}
        ]"#,
        );
        let blocks = thread.blocks();

        let got: Vec<Option<Group>> = rows(blocks)
            .into_iter()
            .map(|row| group(&blocks[row]))
            .collect();

        assert_eq!(
            got,
            [Some(Group {
                kind: Kind::Edit,
                first: "1".to_owned(),
                title: "Edited 2 files".to_owned(),
                count: "4 edits".to_owned(),
                added: 6,
                removed: 5,
                failed: 1,
                running: true,
            })]
        );
    }

    #[test]
    fn other_calls_and_words_part_the_rows() {
        let thread = thread(
            r#"[
            {"type":"tool-start","id":"1","name":"Read","input":"/w/a.rs"},
            {"type":"tool-start","id":"2","name":"Grep","input":"fn"},
            {"type":"tool-start","id":"3","name":"Bash","input":"ls"},
            {"type":"tool-start","id":"4","name":"Bash","input":"ls"},
            {"type":"tool-start","id":"5","name":"Read","input":"/w/a.rs"},
            {"type":"assistant","id":"a","text":"now"},
            {"type":"tool-start","id":"6","name":"Read","input":"/w/a.rs"}
        ]"#,
        );
        let blocks = thread.blocks();

        let got: Vec<(Range<usize>, Option<String>)> = rows(blocks)
            .into_iter()
            .map(|row| (row.clone(), group(&blocks[row]).map(|group| group.title)))
            .collect();

        assert_eq!(
            got,
            [
                (0..2, Some("Searched and read".to_owned())),
                (2..3, None),
                (3..4, None),
                (4..5, None),
                (5..6, None),
                (6..7, None),
            ]
        );
    }
}
