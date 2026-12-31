//! `--by cost`: each workspace's token cost and agent time from its history, joined with the estimate and runtime of
//! its recorded CI jobs. A part nobody recorded stays absent and marks the total partial; it is never zero.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Value, json};

use crate::ci_cost::{self, CiSpent};
use crate::error::HistoryError;
use crate::num::{num, to_f64, to_fixed};
use crate::report::{duration, pad_end, pad_start};
use crate::summary::Summary;

const MISSING: &str = "not recorded";
const UNPRICED: &str = "not priced";

/// One side of a total. `short` says some of what was recorded could not be counted.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Part {
    value: Option<f64>,
    short: bool,
    unpriced: bool,
}

impl Part {
    fn plus(self, other: Self) -> Self {
        Self {
            value: match (self.value, other.value) {
                (Some(first), Some(second)) => Some(first + second),
                (first, second) => first.or(second),
            },
            short: self.short || other.short,
            unpriced: self.unpriced || other.unpriced,
        }
    }
}

/// A CI part and an agent-side part, kept apart so both are shown beside their sum.
#[derive(Debug, Clone, Copy, Default)]
struct Pair {
    ci: Part,
    agent: Part,
    /// A workspace in this sum lacked one side.
    gap: bool,
}

impl Pair {
    const fn of(ci: Part, agent: Part) -> Self {
        Self {
            ci,
            agent,
            gap: ci.value.is_none() || agent.value.is_none(),
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            ci: self.ci.plus(other.ci),
            agent: self.agent.plus(other.agent),
            gap: self.gap || other.gap,
        }
    }

    fn sum(self) -> Option<f64> {
        self.ci.plus(self.agent).value
    }

    const fn partial(self) -> bool {
        self.gap || self.ci.short || self.agent.short
    }

    fn to_json(self, [ci, agent, sum]: [&str; 3]) -> Value {
        // float sums of thousandths leave noise past the cent's hundredth
        let shown = |value: Option<f64>| {
            value.map_or(Value::Null, |value| {
                num((value * 10_000.0).round() / 10_000.0)
            })
        };

        Value::Object(
            [
                (ci, shown(self.ci.value)),
                (agent, shown(self.agent.value)),
                (sum, shown(self.sum())),
                ("partial", Value::Bool(self.partial())),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
        )
    }

    fn cells(self, show: impl Fn(f64) -> String) -> [String; 3] {
        let cell = |part: Part| {
            let absent = if part.unpriced { UNPRICED } else { MISSING };
            part.value.map_or_else(|| absent.to_owned(), &show)
        };
        let mark = if self.partial() && self.sum().is_some() {
            "*"
        } else {
            ""
        };

        [
            cell(self.ci),
            cell(self.agent),
            format!("{}{mark}", cell(self.ci.plus(self.agent))),
        ]
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Spent {
    cost: Pair,
    time: Pair,
}

impl Spent {
    fn of(history: Option<&Summary>, ci: Option<CiSpent>) -> Self {
        let tokens = history.map_or_else(Part::default, |found| {
            let turns = &found.cost;
            let subagents = &found.subagents;
            let priced = turns.priced + subagents.cost.priced;

            Part {
                value: (priced > 0.0).then_some(turns.usd + subagents.cost.usd),
                short: turns.unpriced + subagents.cost.unpriced > 0.0
                    || subagents.measured < subagents.tally.count,
                unpriced: turns.unpriced + subagents.cost.unpriced > 0.0,
            }
        });
        let agent = history
            .filter(|found| found.turns > 0.0)
            .map(|found| found.model_ms + found.tool_ms);
        let estimate = ci.map_or_else(Part::default, |found| Part {
            value: found.usd,
            short: found.not_priced > 0,
            unpriced: found.not_priced > 0,
        });
        let runtime = ci.map(|found| to_f64(found.ms));

        Self {
            cost: Pair::of(estimate, tokens),
            time: Pair::of(
                Part {
                    value: runtime,
                    ..Part::default()
                },
                Part {
                    value: agent,
                    ..Part::default()
                },
            ),
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            cost: self.cost.plus(other.cost),
            time: self.time.plus(other.time),
        }
    }

    fn recorded(self) -> bool {
        self.cost.sum().is_some() || self.time.sum().is_some()
    }

    fn to_json(self) -> Value {
        json!({
            "cost": self.cost.to_json(["ciUsd", "tokenUsd", "usd"]),
            "time": self.time.to_json(["ciMs", "agentMs", "ms"]),
        })
    }

    fn line(self, key: &str, width: usize) -> String {
        self.cost
            .cells(|usd| format!("${}", to_fixed(usd, 3)))
            .into_iter()
            .chain(self.time.cells(duration))
            .fold(pad_end(key, width), |line, cell| {
                format!("{line}  {}", pad_start(&cell, 13))
            })
    }
}

/// One row per workspace, the dearest first, and their total.
#[derive(Debug)]
pub(crate) struct Report {
    rows: Vec<(String, Spent)>,
    total: Spent,
}

/// Joins the folded history of each workspace with its recorded CI jobs.
pub(crate) fn report(history: &[(String, Summary)], ci: &BTreeMap<String, CiSpent>) -> Report {
    let history: BTreeMap<&str, &Summary> = history
        .iter()
        .map(|(ws, summary)| (ws.as_str(), summary))
        .collect();
    let names: BTreeSet<&str> = history
        .keys()
        .copied()
        .chain(ci.keys().map(String::as_str))
        .collect();
    let mut rows: Vec<(String, Spent)> = names
        .into_iter()
        .map(|ws| {
            let spent = Spent::of(history.get(ws).copied(), ci.get(ws).copied());
            (ws.to_owned(), spent)
        })
        .filter(|(_, spent)| spent.recorded())
        .collect();

    rows.sort_by(|(_, first), (_, second)| {
        let usd = |spent: &Spent| spent.cost.sum().unwrap_or_default();
        usd(second).total_cmp(&usd(first))
    });
    let total = rows
        .iter()
        .map(|(_, spent)| *spent)
        .reduce(Spent::plus)
        .unwrap_or_default();

    Report { rows, total }
}

impl Report {
    pub(crate) fn to_json(&self) -> Value {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|(ws, spent)| {
                let mut row = spent.to_json();
                if let Value::Object(fields) = &mut row {
                    fields.insert("ws".to_owned(), Value::String(ws.clone()));
                }
                row
            })
            .collect();

        json!({"basis": ci_cost::BASIS, "rows": rows, "total": self.total.to_json()})
    }

    pub(crate) fn lines(&self) -> Vec<String> {
        if self.rows.is_empty() {
            return vec!["no cost or time recorded for this selection".to_owned()];
        }
        let width = self
            .rows
            .iter()
            .map(|(ws, _)| ws.chars().count())
            .chain(["total".len()])
            .max()
            .unwrap_or_default();
        let head = ["CI est.", "tokens", "cost", "CI runtime", "agent", "time"]
            .iter()
            .fold(pad_end("ws", width), |line, cell| {
                format!("{line}  {}", pad_start(cell, 13))
            });

        [
            format!("CI cost: {}", ci_cost::BASIS),
            "Time is machine time (parallel CI jobs add up), without waiting on you. * = partial"
                .to_owned(),
            head,
        ]
        .into_iter()
        .chain(self.rows.iter().map(|(ws, spent)| spent.line(ws, width)))
        .chain([self.total.line("total", width)])
        .collect()
    }
}

/// Every workspace the armada `name` has used: its live record, else its latest closed one.
pub(crate) fn armada_workspaces(meta: &Path, name: &str) -> Result<BTreeSet<String>, HistoryError> {
    let unknown = || HistoryError::UnknownArmada(name.to_owned());
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(unknown());
    }
    let dir = meta.join("armada");
    let closed = || {
        std::fs::read_dir(dir.join("closed"))
            .ok()?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file = entry.file_name().into_string().ok()?;
                let at: u64 = file
                    .strip_prefix(name)?
                    .strip_prefix('.')?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                Some((at, entry.path()))
            })
            .max()
            .map(|(_, path)| path)
    };
    let live = dir.join(format!("{name}.json"));
    let path = if live.exists() {
        live
    } else {
        closed().ok_or_else(unknown)?
    };
    let text = std::fs::read(&path).map_err(|source| HistoryError::Io {
        action: "read",
        path: path.clone(),
        source,
    })?;
    let record: Value =
        serde_json::from_slice(&text).map_err(|source| HistoryError::Parse { path, source })?;

    let listed = |field: &str| {
        record
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    // a record no change has touched since an earlier release has only its items
    let held = listed("items").filter_map(|item| item.get("workspace"));

    Ok(listed("workspaces")
        .chain(held)
        .filter_map(|ws| ws.as_str().map(str::to_owned))
        .collect())
}

#[cfg(test)]
#[path = "cost_total_tests.rs"]
mod tests;
