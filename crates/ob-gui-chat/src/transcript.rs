use ob_chat::ChatEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub input: String,
    pub reason: Box<str>,
    /// First changed line of an edit.
    pub line: Option<u32>,
    /// `None` while it runs.
    pub output: Option<String>,
    pub failed: bool,
    pub script: Option<Box<str>>,
    pub changed: Option<(u32, u32)>,
    pub millis: Option<u64>,
    pub children: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    User {
        text: String,
    },
    Assistant {
        id: String,
        text: String,
    },
    Thinking {
        id: String,
        text: String,
    },
    /// Boxed to keep a `Block` small.
    Tool(Box<Tool>),
    Error {
        text: String,
    },
    /// What happened to the conversation itself.
    Note {
        text: &'static str,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Transcript {
    blocks: Vec<Block>,
    revisions: Vec<u64>,
    clock: u64,
}

impl Transcript {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Grows with every change, so a renderer re-renders only when it differs. `None` for a missing block.
    #[must_use]
    pub fn revision(&self, index: usize) -> Option<u64> {
        self.revisions.get(index).copied()
    }

    /// Returns the changed or added top-level block; an event naming a missing call is ignored (`None`).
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
                reason,
            } => self.start(
                parent.as_deref(),
                Tool {
                    id,
                    name,
                    input,
                    reason: reason.into(),
                    line: None,
                    output: None,
                    failed: false,
                    script: None,
                    changed: None,
                    millis: None,
                    children: Vec::new(),
                },
            )?,
            ChatEvent::ToolEnd { id, output, failed } => self.end(&id, output, failed)?,
            ChatEvent::Detail {
                id,
                script,
                changed,
                line,
                millis,
            } => self.amend(&id, |tool| {
                tool.line = line.or(tool.line);
                tool.script = script.map(Into::into).or_else(|| tool.script.take());
                tool.changed = changed.or(tool.changed);
                tool.millis = millis.or(tool.millis);
            })?,
            ChatEvent::Cleared => {
                self.blocks.clear();
                self.revisions.clear();
                self.push(Block::Note {
                    text: "Conversation cleared",
                })
            }
            ChatEvent::Compacted => self.push(Block::Note {
                text: "Conversation compacted",
            }),
            ChatEvent::Session { .. }
            | ChatEvent::Commands { .. }
            | ChatEvent::PermissionRequest { .. }
            | ChatEvent::Question { .. }
            | ChatEvent::RequestClosed { .. }
            | ChatEvent::TurnEnd { .. } => return None,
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

    /// Joins the last block when it is the same message, else starts one.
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

    /// A `parent` that is not there puts the call at the top level, so no call is lost.
    fn start(&mut self, parent: Option<&str>, tool: Tool) -> Option<usize> {
        let path = parent.and_then(|id| find_path(&self.blocks, id));
        let Some(path) = path else {
            return Some(self.push(Block::Tool(Box::new(tool))));
        };
        let owner = tool_at(&mut self.blocks, &path)?;
        owner.children.push(Block::Tool(Box::new(tool)));

        path.first().copied()
    }

    fn end(&mut self, id: &str, output: String, failed: bool) -> Option<usize> {
        self.amend(id, |tool| {
            tool.output = Some(output);
            tool.failed = failed;
        })
    }

    fn amend(&mut self, id: &str, change: impl FnOnce(&mut Tool)) -> Option<usize> {
        let path = find_path(&self.blocks, id)?;
        change(tool_at(&mut self.blocks, &path)?);

        path.first().copied()
    }
}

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
            | Block::Error { .. }
            | Block::Note { .. } => None,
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

    #[test]
    fn clearing_drops_what_came_before_and_says_so() {
        let mut transcript = Transcript::new();
        for event in [assistant("a", "old"), ChatEvent::Cleared] {
            transcript.apply(event);
        }

        assert_eq!(
            transcript.blocks(),
            [Block::Note {
                text: "Conversation cleared"
            }]
        );
    }

    fn start(id: &str, parent: Option<&str>) -> ChatEvent {
        ChatEvent::ToolStart {
            id: id.to_owned(),
            parent: parent.map(str::to_owned),
            name: "Bash".to_owned(),
            input: "ls".to_owned(),
            reason: String::new(),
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
        Block::Tool(Box::new(Tool {
            id: id.to_owned(),
            name: "Bash".to_owned(),
            input: "ls".to_owned(),
            reason: "".into(),
            line: None,
            output: output.map(str::to_owned),
            failed,
            script: None,
            changed: None,
            millis: None,
            children,
        }))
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
