//! What each tool call, turn and load added to the context, folded from the context records (`src/context-stats.ts`).

use serde_json::{Map, Value};

use crate::call_views::call_rows;
use crate::calls::contexts;
use crate::num::{js_str, num, round_js};
use crate::record::Record;
use crate::report::{cut, pad_end, pad_start, token_text};

/// Context added by calls of one tool (Bash by its pattern or label).
#[derive(Debug)]
struct Tool {
    key: String,
    calls: f64,
    added: f64,
    max: f64,
}

/// Context a source loaded.
#[derive(Debug)]
struct Load {
    kind: String,
    src: String,
    loads: f64,
    tokens: f64,
}

/// The growth of context per turn.
#[derive(Debug, Default)]
struct Turns {
    count: f64,
    measured: f64,
    added: f64,
    max: f64,
    peak: f64,
}

/// `ContextView`: the tools and loads that added the most, and the per-turn growth.
#[derive(Debug)]
pub struct View {
    tools: Vec<Tool>,
    loads: Vec<Load>,
    turns: Turns,
}

/// Context added by tool, by load source and per turn, most first.
#[must_use]
pub fn view(all: &[(String, Vec<Record>)]) -> View {
    let mut tools: Vec<Tool> = Vec::new();
    let mut loads: Vec<Load> = Vec::new();
    let mut turns = Turns::default();
    for (ws, records) in all {
        let by_call = contexts(records);
        for row in call_rows(ws, records) {
            let Some(added) = by_call.get(row.id.as_str()).and_then(|ch| ch.added) else {
                continue;
            };
            let key = if row.tool == "Bash" {
                row.pattern.clone().unwrap_or_else(|| {
                    if row.label.is_empty() {
                        "Bash".to_owned()
                    } else {
                        format!("({})", row.label)
                    }
                })
            } else {
                row.tool
            };
            let at = if let Some(idx) = tools.iter().position(|item| item.key == key) {
                idx
            } else {
                tools.push(Tool {
                    key,
                    calls: 0.0,
                    added: 0.0,
                    max: 0.0,
                });
                tools.len().saturating_sub(1)
            };
            if let Some(item) = tools.get_mut(at) {
                item.calls += 1.0;
                item.added += added;
                item.max = item.max.max(added);
            }
        }
        for rec in records {
            let Record::Context(ch) = rec else { continue };
            turns.count += 1.0;
            turns.peak = turns.peak.max(ch.end.unwrap_or(0.0));
            if let Some(added) = ch.added {
                turns.measured += 1.0;
                turns.added += added;
                turns.max = turns.max.max(added);
            }
            for line in &ch.loads {
                let at = if let Some(idx) = loads
                    .iter()
                    .position(|elem| elem.kind == line.kind && elem.src == line.src)
                {
                    idx
                } else {
                    loads.push(Load {
                        kind: line.kind.clone(),
                        src: line.src.clone(),
                        loads: 0.0,
                        tokens: 0.0,
                    });
                    loads.len().saturating_sub(1)
                };
                if let Some(elem) = loads.get_mut(at) {
                    elem.loads += 1.0;
                    elem.tokens += line.tokens;
                }
            }
        }
    }
    tools.sort_by(|first, second| second.added.total_cmp(&first.added));
    loads.sort_by(|first, second| second.tokens.total_cmp(&first.tokens));
    View {
        tools,
        loads,
        turns,
    }
}

impl View {
    /// The view as the JSON the TypeScript command prints.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let tools = self.tools.iter().map(|item| {
            let mut meta = Map::new();
            meta.insert("key".to_owned(), Value::String(item.key.clone()));
            meta.insert("calls".to_owned(), num(item.calls));
            meta.insert("added".to_owned(), num(item.added));
            meta.insert("max".to_owned(), num(item.max));
            Value::Object(meta)
        });
        let loads = self.loads.iter().map(|line| {
            let mut meta = Map::new();
            meta.insert("kind".to_owned(), Value::String(line.kind.clone()));
            meta.insert("src".to_owned(), Value::String(line.src.clone()));
            meta.insert("loads".to_owned(), num(line.loads));
            meta.insert("tokens".to_owned(), num(line.tokens));
            Value::Object(meta)
        });
        let mut turns = Map::new();
        turns.insert("turns".to_owned(), num(self.turns.count));
        turns.insert("measured".to_owned(), num(self.turns.measured));
        turns.insert("added".to_owned(), num(self.turns.added));
        turns.insert("max".to_owned(), num(self.turns.max));
        turns.insert("peak".to_owned(), num(self.turns.peak));
        let mut meta = Map::new();
        meta.insert("tools".to_owned(), Value::Array(tools.collect()));
        meta.insert("loads".to_owned(), Value::Array(loads.collect()));
        meta.insert("turns".to_owned(), Value::Object(turns));
        Value::Object(meta)
    }

    /// `--by context` as text, at most `limit` lines of each list.
    #[must_use]
    pub fn lines(&self, limit: usize) -> Vec<String> {
        let item = &self.turns;
        if item.count <= 0.0 && self.tools.is_empty() {
            return vec!["no context recorded yet: it fills as turns stop".to_owned()];
        }
        let growth = if item.measured > 0.0 {
            format!(
                ", growth per turn mean {}, largest {}",
                token_text(Some(round_js(item.added / item.measured))),
                token_text(Some(item.max))
            )
        } else {
            String::new()
        };
        let mut out = vec![
            format!(
                "turns: {}, peak context {}{growth}",
                js_str(item.count),
                token_text(Some(item.peak))
            ),
            String::new(),
            "added by tool call (estimated):".to_owned(),
        ];
        for tool in self.tools.iter().take(limit) {
            out.push(format!(
                "  {} {}× {} total {} mean {} max",
                pad_end(&cut(&tool.key, 44), 44),
                pad_start(&js_str(tool.calls), 5),
                pad_start(&token_text(Some(tool.added)), 7),
                pad_start(&token_text(Some(round_js(tool.added / tool.calls))), 7),
                pad_start(&token_text(Some(tool.max)), 7),
            ));
        }
        if !self.loads.is_empty() {
            out.push(String::new());
            out.push("loaded by source (estimated from the text):".to_owned());
            for line in self.loads.iter().take(limit) {
                out.push(format!(
                    "  {} {} {}× {}",
                    pad_end(&line.kind, 8),
                    pad_end(&cut(&line.src, 60), 60),
                    pad_start(&js_str(line.loads), 4),
                    pad_start(&token_text(Some(line.tokens)), 7),
                ));
            }
        }
        out
    }
}
