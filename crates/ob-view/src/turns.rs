//! The turns view: the ring joined with the workspace's history by `ob_turn::timeline`, as the TUI turns pane reads it.

use ob_proto::gui::{CategoryTotal, ToolCalls, Turn, TurnCategory, TurnChecks, TurnFile, Turns};
use ob_turn::category::{Category, totals};
use ob_turn::timeline::{self, Record, RingTurn, TurnEntry, entries_of, record_of};
use serde::Deserialize;
use serde_json::Value;

/// What the turns view reads of a ring entry; its start and end trees are not shown.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RingTurnIn {
    pub at: u64,
    #[serde(default)]
    pub ended_at: Option<u64>,
    /// The end trees: present once the turn stopped.
    #[serde(default)]
    pub end: Option<Value>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub files: Option<Vec<TurnFile>>,
}

/// The inputs of `GET /view/turns/<ws>`: the workspace's turn ring, oldest first, its history records and the time.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub ring: Vec<RingTurnIn>,
    #[serde(default)]
    pub history: Vec<Value>,
    /// Epoch ms: where a running turn's duration ends.
    #[serde(default)]
    pub now: u64,
}

fn ring_turn(turn: &RingTurnIn) -> RingTurn {
    RingTurn {
        at: turn.at,
        ended_at: turn.ended_at,
        ended: turn.end.is_some(),
        prompt: turn.prompt.clone(),
        files: turn
            .files
            .iter()
            .flatten()
            .map(|file| timeline::TurnFile {
                repo: file.repo.clone(),
                path: file.path.clone(),
                added: file.added,
                deleted: file.deleted,
            })
            .collect(),
    }
}

const fn category_of(category: Category) -> TurnCategory {
    match category {
        Category::Plan => TurnCategory::Planning,
        Category::Explore => TurnCategory::Exploring,
        Category::Implement => TurnCategory::Implementing,
        Category::Validate => TurnCategory::Validating,
        Category::Review => TurnCategory::Reviewing,
        Category::Feedback => TurnCategory::Feedback,
        Category::Sync => TurnCategory::SyncingMain,
        Category::Ci => TurnCategory::FixingCi,
        Category::Ship => TurnCategory::Shipping,
        Category::Delegate => TurnCategory::Delegating,
        Category::Wait => TurnCategory::Waiting,
        Category::Other => TurnCategory::Other,
    }
}

fn turn_of(item: RingTurnIn, entry: TurnEntry) -> Turn {
    Turn {
        at: item.at,
        ended_at: item.ended_at,
        prompt: item.prompt,
        files: item.files.unwrap_or_default(),
        running: entry.running,
        category: Some(category_of(entry.category)),
        tools: entry
            .tools
            .into_iter()
            .map(|(tool, calls)| ToolCalls { tool, calls })
            .collect(),
        checks: (entry.checks > 0).then_some(TurnChecks {
            run: entry.checks,
            failed: entry.failed_checks,
        }),
        context_added: entry.context_added,
        context_after: entry.context_after,
    }
}

/// The turns of `ws`, oldest first, and their totals per category; a turn with no recorded files lists none.
#[must_use]
pub fn turns(input: Input) -> Turns {
    let ring: Vec<RingTurn> = input.ring.iter().map(ring_turn).collect();
    let records: Vec<Record> = input.history.iter().filter_map(record_of).collect();
    let mut entries = entries_of(&ring, &records, input.now);
    let counted: Vec<_> = entries.iter().map(TurnEntry::counted).collect();
    let (shares, _) = totals(&counted);

    entries.reverse();

    Turns {
        ws: input.ws,
        turns: input
            .ring
            .into_iter()
            .zip(entries)
            .map(|(item, entry)| turn_of(item, entry))
            .collect(),
        categories: shares
            .into_iter()
            .map(|share| CategoryTotal {
                category: category_of(share.category),
                turns: share.turns,
                ms: share.ms,
                tokens: share.tokens,
                output: share.output,
            })
            .collect(),
    }
}
