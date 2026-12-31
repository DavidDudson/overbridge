//! Each workspace's cost and time, from its history and its recorded CI jobs.
//!
//! `--by cost` joins token cost and agent time with the estimate and runtime of the CI jobs. A part nobody recorded
//! stays absent and marks the total partial; it is never zero. So does a part whose log was cut inside the window.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Value, json};

use crate::ci_cost::{self, CiSpent};
use crate::ci_prices::RunnerRates;
use crate::error::HistoryError;
use crate::num::{num, to_f64, to_fixed};
use crate::prices::Prices;
use crate::record::Record;
use crate::report::{duration, pad_end, pad_start};
use crate::store::{self, Files, Logs};
use crate::summary::{self, Summary};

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

/// The workspaces whose history or CI jobs were cut away from the window, as the markers beside the logs say.
#[derive(Debug, Default)]
pub(crate) struct Lost {
    history: BTreeSet<String>,
    ci: BTreeSet<String>,
}

impl Lost {
    /// `read` holds the times of each workspace's history lines that were read. The server's store may still hold
    /// what the file dropped, which takes both ends of the dropped range: it may have missed the newer lines.
    pub(crate) fn find<'a>(
        meta: &Path,
        read: impl IntoIterator<Item = (&'a str, Vec<f64>)>,
        since: f64,
        wanted: impl Fn(&str) -> bool,
    ) -> Self {
        let history = read
            .into_iter()
            .filter(|(ws, times)| {
                ob_fs::trimmed(&store::file_for(&meta.join("history"), ws)).is_some_and(|cut| {
                    let held = times.iter().any(|at| *at <= cut.from)
                        && times.iter().any(|at| (*at - cut.to).abs() < f64::EPSILON);
                    cut.to >= since && !held
                })
            })
            .map(|(ws, _)| ws.to_owned())
            .collect();
        let ci = ob_fs::trimmed(&store::file_for(&meta.join("ci-jobs"), "jobs"))
            .into_iter()
            .flat_map(|cut| cut.ws)
            .filter(|(ws, newest)| *newest >= since && wanted(ws))
            .map(|(ws, _)| ws)
            .collect();

        Self { history, ci }
    }
}

impl Spent {
    /// Marks the agent side when its history lost lines, which leaves what remains too low.
    fn with_history_cut(mut self, cut: bool) -> Self {
        for pair in [&mut self.cost, &mut self.time] {
            pair.agent.short |= cut;
        }
        self
    }

    /// Marks the CI side when the ledger lost jobs.
    fn with_jobs_cut(mut self, cut: bool) -> Self {
        for pair in [&mut self.cost, &mut self.time] {
            pair.ci.short |= cut;
        }
        self
    }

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

    fn figures(self) -> Figures {
        let Self { cost, time } = self;

        Figures {
            ci_usd: cost.ci.value,
            token_usd: cost.agent.value,
            usd: cost.sum(),
            ci_ms: time.ci.value,
            agent_ms: time.agent.value,
            ms: time.sum(),
            cost_partial: cost.partial(),
            time_partial: time.partial(),
            ci_unpriced: cost.ci.unpriced,
            token_unpriced: cost.agent.unpriced,
        }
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

/// What the root `config.yml` says tokens and CI runners cost.
#[derive(Debug, Clone, Default)]
pub struct Pricing {
    pub prices: Option<Prices>,
    pub runner_rates: RunnerRates,
}

impl Pricing {
    /// From the parsed root config; a block that does not parse counts as absent.
    #[must_use]
    pub fn of(config: &Value) -> Self {
        Self {
            prices: config
                .get("prices")
                .filter(|found| found.as_object().is_some_and(|found| !found.is_empty()))
                .and_then(|found| serde_json::from_value(found.clone()).ok()),
            runner_rates: config
                .get("runnerRates")
                .and_then(|found| serde_json::from_value(found.clone()).ok())
                .unwrap_or_default(),
        }
    }
}

/// The figures of one workspace, or of several summed. An absent part was not recorded.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts about two sums"
)]
pub struct Figures {
    pub ci_usd: Option<f64>,
    pub token_usd: Option<f64>,
    pub usd: Option<f64>,
    pub ci_ms: Option<f64>,
    pub agent_ms: Option<f64>,
    pub ms: Option<f64>,
    pub cost_partial: bool,
    pub time_partial: bool,
    pub ci_unpriced: bool,
    pub token_unpriced: bool,
}

/// Each workspace's figures, the dearest first, and their total.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub rows: Vec<(String, Figures)>,
    pub total: Figures,
}

/// Where the two sides of a total are read from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) meta: &'a Path,
    pub(crate) logs: &'a dyn Logs,
    pub(crate) prices: Option<&'a Prices>,
    pub(crate) runner_rates: &'a RunnerRates,
}

/// The totals `history --by cost` prints, for the workspaces in `names` (all of them without it).
///
/// # Errors
///
/// When a history file cannot be read.
pub fn totals(
    meta: &Path,
    pricing: &Pricing,
    since: f64,
    names: Option<&BTreeSet<String>>,
) -> Result<Totals, HistoryError> {
    let source = Source {
        meta,
        logs: &Files(meta),
        prices: pricing.prices.as_ref(),
        runner_rates: &pricing.runner_rates,
    };

    joined(source, since, names).map(|found| found.totals())
}

pub(crate) fn joined(
    source: Source<'_>,
    since: f64,
    names: Option<&BTreeSet<String>>,
) -> Result<Report, HistoryError> {
    let records: Vec<(String, Vec<Record>)> = match names {
        Some(names) => names
            .iter()
            .map(|ws| {
                let records = store::records_since(source.logs, "history", ws, since);
                (ws.clone(), records)
            })
            .collect(),
        None => crate::perf::read_all(source.logs, "history", since)?,
    };
    let times = records
        .iter()
        .map(|(ws, records)| (ws.as_str(), records.iter().map(Record::at).collect()));
    let lost = Lost::find(source.meta, times, since, |ws| {
        names.is_none_or(|names| names.contains(ws))
    });
    let history: Vec<(String, Summary)> = records
        .into_iter()
        .map(|(ws, records)| {
            let within: Vec<&Record> = records.iter().filter(|rec| rec.at() >= since).collect();
            (ws, summary::fold(&within, source.prices))
        })
        .collect();
    let jobs = ci_jobs(source.meta);
    let filter = ci_cost::Filter {
        since,
        ..ci_cost::Filter::default()
    };
    let mut ci = ci_cost::report(&jobs, source.runner_rates, filter, ci_cost::Group::Ws).spent();
    ci.retain(|ws, _| names.is_none_or(|names| names.contains(ws)));

    Ok(report(&history, &ci, &lost))
}

/// The CI ledger, read from its file and never through a `Logs`: the server's store keeps no CI rows.
pub(crate) fn ci_jobs(meta: &Path) -> Vec<u8> {
    Files(meta).lines("ci-jobs", "jobs")
}

/// One row per workspace, the dearest first, and their total.
#[derive(Debug)]
pub(crate) struct Report {
    rows: Vec<(String, Spent)>,
    total: Spent,
    cut: bool,
}

/// Joins the folded history of each workspace with its recorded CI jobs.
pub(crate) fn report(
    history: &[(String, Summary)],
    ci: &BTreeMap<String, CiSpent>,
    lost: &Lost,
) -> Report {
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
            let spent = Spent::of(history.get(ws).copied(), ci.get(ws).copied())
                .with_history_cut(lost.history.contains(ws))
                .with_jobs_cut(lost.ci.contains(ws));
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
        .unwrap_or_default()
        // a workspace whose every job was cut has no row to carry its mark
        .with_history_cut(!lost.history.is_empty())
        .with_jobs_cut(!lost.ci.is_empty());

    let cut = !lost.history.is_empty() || !lost.ci.is_empty();

    Report { rows, total, cut }
}

impl Report {
    fn totals(&self) -> Totals {
        Totals {
            rows: self
                .rows
                .iter()
                .map(|(ws, spent)| (ws.clone(), spent.figures()))
                .collect(),
            total: self.total.figures(),
        }
    }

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
        if self.rows.is_empty() && self.cut {
            return vec![
                "nothing left for this selection: records inside the window were trimmed"
                    .to_owned(),
            ];
        }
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
