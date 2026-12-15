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
            let Some(added) = by_call.get(row.id.as_str()).and_then(|c| c.added) else {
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
            let at = if let Some(i) = tools.iter().position(|t| t.key == key) {
                i
            } else {
                tools.push(Tool {
                    key,
                    calls: 0.0,
                    added: 0.0,
                    max: 0.0,
                });
                tools.len().saturating_sub(1)
            };
            if let Some(t) = tools.get_mut(at) {
                t.calls += 1.0;
                t.added += added;
                t.max = t.max.max(added);
            }
        }
        for r in records {
            let Record::Context(c) = r else { continue };
            turns.count += 1.0;
            turns.peak = turns.peak.max(c.end.unwrap_or(0.0));
            if let Some(added) = c.added {
                turns.measured += 1.0;
                turns.added += added;
                turns.max = turns.max.max(added);
            }
            for l in &c.loads {
                let at = if let Some(i) = loads
                    .iter()
                    .position(|x| x.kind == l.kind && x.src == l.src)
                {
                    i
                } else {
                    loads.push(Load {
                        kind: l.kind.clone(),
                        src: l.src.clone(),
                        loads: 0.0,
                        tokens: 0.0,
                    });
                    loads.len().saturating_sub(1)
                };
                if let Some(x) = loads.get_mut(at) {
                    x.loads += 1.0;
                    x.tokens += l.tokens;
                }
            }
        }
    }
    tools.sort_by(|a, b| b.added.total_cmp(&a.added));
    loads.sort_by(|a, b| b.tokens.total_cmp(&a.tokens));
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
        let tools = self.tools.iter().map(|t| {
            let mut m = Map::new();
            m.insert("key".to_owned(), Value::String(t.key.clone()));
            m.insert("calls".to_owned(), num(t.calls));
            m.insert("added".to_owned(), num(t.added));
            m.insert("max".to_owned(), num(t.max));
            Value::Object(m)
        });
        let loads = self.loads.iter().map(|l| {
            let mut m = Map::new();
            m.insert("kind".to_owned(), Value::String(l.kind.clone()));
            m.insert("src".to_owned(), Value::String(l.src.clone()));
            m.insert("loads".to_owned(), num(l.loads));
            m.insert("tokens".to_owned(), num(l.tokens));
            Value::Object(m)
        });
        let mut turns = Map::new();
        turns.insert("turns".to_owned(), num(self.turns.count));
        turns.insert("measured".to_owned(), num(self.turns.measured));
        turns.insert("added".to_owned(), num(self.turns.added));
        turns.insert("max".to_owned(), num(self.turns.max));
        turns.insert("peak".to_owned(), num(self.turns.peak));
        let mut m = Map::new();
        m.insert("tools".to_owned(), Value::Array(tools.collect()));
        m.insert("loads".to_owned(), Value::Array(loads.collect()));
        m.insert("turns".to_owned(), Value::Object(turns));
        Value::Object(m)
    }

    /// `--by context` as text, at most `limit` lines of each list.
    #[must_use]
    pub fn lines(&self, limit: usize) -> Vec<String> {
        let t = &self.turns;
        if t.count <= 0.0 && self.tools.is_empty() {
            return vec!["no context recorded yet: it fills as turns stop".to_owned()];
        }
        let growth = if t.measured > 0.0 {
            format!(
                ", growth per turn mean {}, largest {}",
                token_text(Some(round_js(t.added / t.measured))),
                token_text(Some(t.max))
            )
        } else {
            String::new()
        };
        let mut out = vec![
            format!(
                "turns: {}, peak context {}{growth}",
                js_str(t.count),
                token_text(Some(t.peak))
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
            for l in self.loads.iter().take(limit) {
                out.push(format!(
                    "  {} {} {}× {}",
                    pad_end(&l.kind, 8),
                    pad_end(&cut(&l.src, 60), 60),
                    pad_start(&js_str(l.loads), 4),
                    pad_start(&token_text(Some(l.tokens)), 7),
                ));
            }
        }
        out
    }
}
