//! The turns view: the ring joined with history by `ob_turn::timeline`, as the TUI turns pane reads it.

use ob_proto::gui::{CategoryTotal, ToolCalls, Turn, TurnCategory, TurnChecks, TurnFile, Turns};
use ob_turn::category::{Category, totals};
use ob_turn::timeline::{self, Record, RingTurn, TurnEntry, entries_of, record_of};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RingTurnIn {
    pub at: u64,
    #[serde(default)]
    pub ended_at: Option<u64>,
    /// Present once the turn stopped.
    #[serde(default)]
    pub end: Option<Value>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub files: Option<Vec<TurnFile>>,
}

/// `GET /view/turns/<ws>`; `ring` is oldest first.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub ring: Vec<RingTurnIn>,
    #[serde(default)]
    pub history: Vec<Value>,
    /// Epoch ms; a running turn ends here.
    #[serde(default)]
    pub now: u64,
    #[serde(default)]
    pub context: Option<ContextReading>,
}

/// The statusline's reading of the context window, from `<meta>/context/<ws>.json`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct ContextReading {
    /// Epoch ms.
    pub at: f64,
    /// Percent of the window in use.
    #[serde(default)]
    pub pct: Option<f64>,
    /// Window size in tokens; estimated from `pct` when absent.
    #[serde(default)]
    pub window: Option<u64>,
}

const WINDOW: u64 = 200_000;
const LARGE_WINDOW: u64 = 1_000_000;
/// How far apart a reading and the end of a turn may be to describe one moment.
const SAME_MOMENT_MS: f64 = 60_000.0;
/// A lower percent is rounded too coarsely to tell the windows apart.
const LEAST_PCT: f64 = 2.0;

fn window_of(reading: ContextReading, turns: &[Turn]) -> Option<u64> {
    reading.window.filter(|window| *window > 0).or_else(|| {
        let pct = reading.pct.filter(|pct| *pct >= LEAST_PCT)?;
        let last = turns
            .iter()
            .filter(|turn| number(turn.at).is_some_and(|at| at <= reading.at))
            .max_by_key(|turn| turn.at)?;
        last.ended_at
            .and_then(number)
            .filter(|ended| (reading.at - ended).abs() <= SAME_MOMENT_MS)?;
        let estimate = number(last.context_after?)? * 100.0 / pct;

        match estimate {
            150_000.0..=300_000.0 => Some(WINDOW),
            750_000.0..=1_500_000.0 => Some(LARGE_WINDOW),
            _ => None,
        }
    })
}

fn number(value: impl Into<Value>) -> Option<f64> {
    value.into().as_f64()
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
            // Their inner calls are counted already.
            .filter(|(tool, _)| !matches!(tool.as_str(), "REPL" | "Poll"))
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

/// Oldest first, with totals per category.
#[must_use]
pub fn turns(input: Input) -> Turns {
    let ring: Vec<RingTurn> = input.ring.iter().map(ring_turn).collect();
    let records: Vec<Record> = input.history.iter().filter_map(record_of).collect();
    let mut entries = entries_of(&ring, &records, input.now);
    let counted: Vec<_> = entries.iter().map(TurnEntry::counted).collect();
    let (shares, _) = totals(&counted);

    entries.reverse();
    let turns: Vec<Turn> = input
        .ring
        .into_iter()
        .zip(entries)
        .map(|(item, entry)| turn_of(item, entry))
        .collect();

    Turns {
        ws: input.ws,
        context_window: input.context.and_then(|reading| window_of(reading, &turns)),
        turns,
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::given(json!({"at": 2000, "window": 500_000}), Some(500_000))]
    #[case::small(json!({"at": 2000, "pct": 42}), Some(200_000))]
    #[case::large(json!({"at": 2000, "pct": 8}), Some(1_000_000))]
    #[case::too_coarse(json!({"at": 2000, "pct": 1}), None)]
    #[case::before_every_turn(json!({"at": 500, "pct": 42}), None)]
    #[case::between_the_windows(json!({"at": 2000, "pct": 17}), None)]
    #[case::long_after_the_turn(json!({"at": 100_000, "pct": 42}), None)]
    #[case::during_the_next_turn(json!({"at": 3500, "pct": 42}), None)]
    fn the_window_comes_from_the_reading(#[case] context: Value, #[case] want: Option<u64>) {
        let input: Input = serde_json::from_value(json!({
            "ws": "w",
            "ring": [{"at": 1000, "end": {}, "endedAt": 1500}, {"at": 3000}],
            "history": [{"kind": "context", "at": 1200, "added": 4000, "end": 84_000}],
            "context": context,
        }))
        .expect("input");

        assert_eq!(turns(input).context_window, want);
    }

    #[test]
    fn tool_counts_leave_out_the_script_wrappers() {
        let call =
            |tool: &str| json!({"kind": "claude", "at": 1200, "event": "PreToolUse", "tool": tool});
        let input: Input = serde_json::from_value(json!({
            "ws": "w",
            "ring": [{"at": 1000, "end": {}, "endedAt": 1500}],
            "history": [call("REPL"), call("Bash"), call("Poll")],
        }))
        .expect("input");

        let counted: Vec<_> = turns(input)
            .turns
            .into_iter()
            .flat_map(|turn| turn.tools)
            .map(|calls| (calls.tool, calls.calls))
            .collect();

        assert_eq!(counted, [("Bash".to_owned(), 1)]);
    }
}
