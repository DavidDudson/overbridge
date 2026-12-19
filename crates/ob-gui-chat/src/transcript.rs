//! The transcript: the blocks the events of one conversation build, in order.

use crate::event::ChatEvent;

/// A tool call, with the calls a subagent made under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// The call.
    pub id: String,
    /// The tool's name.
    pub name: String,
    /// What it was asked.
    pub input: String,
    /// What it returned; `None` while it runs.
    pub output: Option<String>,
    /// Whether it failed.
    pub failed: bool,
    /// The calls made while this one ran, in order.
    pub children: Vec<Block>,
}

/// One block of the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A message of the user.
    User {
        /// The message.
        text: String,
    },
    /// Text of the assistant, growing while it streams.
    Assistant {
        /// The message.
        id: String,
        /// The text so far.
        text: String,
    },
    /// The assistant's thinking, growing while it streams.
    Thinking {
        /// The thought.
        id: String,
        /// The text so far.
        text: String,
    },
    /// A tool call.
    Tool(Tool),
    /// An error that is not one tool's failure.
    Error {
        /// What went wrong.
        text: String,
    },
}

/// The blocks of a conversation and how often each last changed.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    blocks: Vec<Block>,
    revisions: Vec<u64>,
    clock: u64,
}

impl Transcript {
    /// An empty transcript.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The blocks, oldest first.
    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// When block `index` last changed, as a number that grows with every change; a renderer re-renders a block
    /// only when this differs from the number it saw. `None` for a block that does not exist.
    #[must_use]
    pub fn revision(&self, index: usize) -> Option<u64> {
        self.revisions.get(index).copied()
    }

    /// Applies one event. Returns the index of the top-level block it changed or added; `None` when the event
    /// names a call that is not there, which is ignored.
    pub fn apply(&mut self, event: ChatEvent) -> Option<usize> {
        let touched = match event {
            ChatEvent::User { text } => self.push(Block::User { text }),
            ChatEvent::Error { text } => self.push(Block::Error { text }),
            ChatEvent::Assistant { id, text } => self.stream(id, text, false),
            ChatEvent::Thinking { id, text } => self.stream(id, text, true),
            ChatEvent::ToolStart {
                id,
                parent,
                name,
                input,
            } => self.start(
                parent.as_deref(),
                Tool {
                    id,
                    name,
                    input,
                    output: None,
                    failed: false,
                    children: Vec::new(),
                },
            )?,
            ChatEvent::ToolEnd { id, output, failed } => self.end(&id, output, failed)?,
        };
        self.stamp(touched);

        Some(touched)
    }

    fn stamp(&mut self, index: usize) {
        self.clock = self.clock.saturating_add(1);
        if let Some(slot) = self.revisions.get_mut(index) {
            *slot = self.clock;
        }
    }

    fn push(&mut self, block: Block) -> usize {
        self.blocks.push(block);
        self.revisions.push(0);

        self.blocks.len().saturating_sub(1)
    }

    /// Appends a delta to the last block when it is the same message, else starts a block.
    fn stream(&mut self, id: String, delta: String, thinking: bool) -> usize {
        let last = self.blocks.len().saturating_sub(1);
        match self.blocks.last_mut() {
            Some(Block::Thinking { id: own, text }) if thinking && *own == id => {
                text.push_str(&delta);
                last
            }
            Some(Block::Assistant { id: own, text }) if !thinking && *own == id => {
                text.push_str(&delta);
                last
            }
            _other if thinking => self.push(Block::Thinking { id, text: delta }),
            _other => self.push(Block::Assistant { id, text: delta }),
        }
    }

    /// Adds a call at the top level, or under the running call `parent` names. A `parent` that is not there
    /// puts the call at the top level, so no call is lost.
    fn start(&mut self, parent: Option<&str>, tool: Tool) -> Option<usize> {
        let path = parent.and_then(|id| find_path(&self.blocks, id));
        let Some(path) = path else {
            return Some(self.push(Block::Tool(tool)));
        };
        let owner = tool_at(&mut self.blocks, &path)?;
        owner.children.push(Block::Tool(tool));

        path.first().copied()
    }

    fn end(&mut self, id: &str, output: String, failed: bool) -> Option<usize> {
        let path = find_path(&self.blocks, id)?;
        let tool = tool_at(&mut self.blocks, &path)?;
        tool.output = Some(output);
        tool.failed = failed;

        path.first().copied()
    }
}

/// The indexes that lead to the call `id`, from the top level down.
fn find_path(blocks: &[Block], id: &str) -> Option<Vec<usize>> {
    blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| match block {
            Block::Tool(tool) if tool.id == id => Some(vec![index]),
            Block::Tool(tool) => find_path(&tool.children, id).map(|mut rest| {
                rest.insert(0, index);
                rest
            }),
            Block::User { .. }
            | Block::Assistant { .. }
            | Block::Thinking { .. }
            | Block::Error { .. } => None,
        })
}

fn tool_at<'a>(blocks: &'a mut [Block], path: &[usize]) -> Option<&'a mut Tool> {
    let (first, rest) = path.split_first()?;
    let Some(Block::Tool(tool)) = blocks.get_mut(*first) else {
        return None;
    };
    if rest.is_empty() {
        Some(tool)
    } else {
        tool_at(&mut tool.children, rest)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn assistant(id: &str, text: &str) -> ChatEvent {
        ChatEvent::Assistant {
            id: id.to_owned(),
            text: text.to_owned(),
        }
    }

    fn thinking(id: &str, text: &str) -> ChatEvent {
        ChatEvent::Thinking {
            id: id.to_owned(),
            text: text.to_owned(),
        }
    }

    fn start(id: &str, parent: Option<&str>) -> ChatEvent {
        ChatEvent::ToolStart {
            id: id.to_owned(),
            parent: parent.map(str::to_owned),
            name: "Bash".to_owned(),
            input: "ls".to_owned(),
        }
    }

    fn end(id: &str, output: &str, failed: bool) -> ChatEvent {
        ChatEvent::ToolEnd {
            id: id.to_owned(),
            output: output.to_owned(),
            failed,
        }
    }

    fn tool(id: &str, output: Option<&str>, failed: bool, children: Vec<Block>) -> Block {
        Block::Tool(Tool {
            id: id.to_owned(),
            name: "Bash".to_owned(),
            input: "ls".to_owned(),
            output: output.map(str::to_owned),
            failed,
            children,
        })
    }

    fn built(events: Vec<ChatEvent>) -> Transcript {
        let mut transcript = Transcript::new();
        for event in events {
            transcript.apply(event);
        }
        transcript
    }

    #[test]
    fn deltas_of_one_message_join_and_another_id_or_kind_starts_a_block() {
        let transcript = built(vec![
            assistant("a", "Hel"),
            assistant("a", "lo"),
            thinking("t", "hm"),
            thinking("t", "m"),
            assistant("b", "Bye"),
            assistant("b", "!"),
        ]);

        assert_eq!(
            transcript.blocks(),
            [
                Block::Assistant {
                    id: "a".to_owned(),
                    text: "Hello".to_owned()
                },
                Block::Thinking {
                    id: "t".to_owned(),
                    text: "hmm".to_owned()
                },
                Block::Assistant {
                    id: "b".to_owned(),
                    text: "Bye!".to_owned()
                },
            ]
        );
    }

    #[test]
    fn a_call_under_a_running_call_is_grouped_however_deep() {
        let transcript = built(vec![
            start("agent", None),
            start("inner", Some("agent")),
            start("leaf", Some("inner")),
            end("leaf", "ok", false),
            end("inner", "bad", true),
            start("orphan", Some("missing")),
        ]);

        assert_eq!(
            transcript.blocks(),
            [
                tool(
                    "agent",
                    None,
                    false,
                    vec![tool(
                        "inner",
                        Some("bad"),
                        true,
                        vec![tool("leaf", Some("ok"), false, vec![])]
                    )]
                ),
                tool("orphan", None, false, vec![]),
            ]
        );
    }

    #[test]
    fn an_event_reports_the_top_level_block_it_changed_and_its_revision() {
        let mut transcript = Transcript::new();
        let got = [
            transcript.apply(start("agent", None)),
            transcript.apply(assistant("a", "x")),
            transcript.apply(start("inner", Some("agent"))),
            transcript.apply(end("nope", "", false)),
        ];

        assert_eq!(got, [Some(0), Some(1), Some(0), None]);
        assert_eq!(
            [
                transcript.revision(0),
                transcript.revision(1),
                transcript.revision(2)
            ],
            [Some(3), Some(2), None]
        );
    }
}
