//! The rows the dashboard's extra sections draw: stages, reclaims, pull requests, cycles, queue pressure and idle claims (`src/history-report.ts`).

use ob_history::num::{js_str, round_js, to_fixed};
use ob_table::{Cell, Column, Kind};
use serde::Deserialize;

use crate::fmt::{duration, format_tokens, format_usd, pct};
use crate::text::{head, pad_end, pad_start};

/// Time, turns, tokens and checks of one lifecycle stage.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct StageTally {
    pub stage: String,
    pub entries: f64,
    pub reentries: f64,
    pub wall_ms: f64,
    pub turns: f64,
    pub turn_ms: f64,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub subagent_tokens: f64,
    pub cost_usd: f64,
    pub subagent_cost_usd: f64,
    pub checks: f64,
    pub check_failures: f64,
    pub external_wait_ms: f64,
}

/// A workspace whose build and test processes the reclaimer force-stopped.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ReclaimRow {
    pub ws: String,
    pub count: f64,
    pub cpu: f64,
    pub memory: f64,
    pub slept: f64,
    pub reniced: f64,
    pub slept_ms: f64,
    pub last_at: f64,
    pub last: String,
}

/// The task counts of one workspace.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskRow {
    pub ws: String,
    pub left: f64,
    pub blocked: f64,
    pub acs_met: f64,
    pub acs_skipped: f64,
    pub acs_open: f64,
    pub removed: bool,
}

/// One pull request of the window: cost, turns, reruns and lifecycle times.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct PrRow {
    pub ws: String,
    pub repo: String,
    pub number: f64,
    pub state: String,
    pub turns: f64,
    pub cost_usd: Option<f64>,
    pub unpriced_turns: f64,
    pub check_reruns: f64,
    pub commits_after_open: Option<f64>,
    pub open_to_green_ms: Option<f64>,
    pub green_to_merge_ms: Option<f64>,
    pub open_to_merge_ms: Option<f64>,
    pub review_wait_ms: Option<f64>,
    pub review_resolve_ms: Option<f64>,
}

/// A workspace's trip from creation to merge.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct CycleRow {
    pub ws: String,
    pub items: Vec<String>,
    pub to_first_commit_ms: Option<f64>,
    pub to_pr_ms: Option<f64>,
    pub to_merge_ms: Option<f64>,
    pub total_ms: Option<f64>,
}

/// A claim with no turn in a while.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct IdleWorkspace {
    pub ws: String,
    pub idle_days: f64,
    pub last_turn_at: Option<f64>,
}

/// Wait in the check queue by cause.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct WaitsMs {
    pub queue: f64,
    pub head_of_line: f64,
    pub parallel: f64,
    pub heavy: f64,
    pub load: f64,
    pub cpu: f64,
    pub overhead: f64,
    pub detached: f64,
}

/// The queue pressure of one hour of the day.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct HourPressure {
    pub hour: f64,
    pub runs: f64,
    pub waited: f64,
    pub queued_ms: f64,
    pub depth_sum: f64,
    pub max_depth: f64,
    pub cap_ms: f64,
    pub gate_ms: f64,
    pub waits_ms: WaitsMs,
}

/// Check queue pressure over the window.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct CheckPressure {
    pub max_parallel: Option<f64>,
    pub runs: f64,
    pub waited: f64,
    pub queued_ms: f64,
    pub max_depth: f64,
    pub cap_ms: f64,
    pub gate_ms: f64,
    pub waits_ms: WaitsMs,
    pub unattributed_ms: f64,
    pub untracked_ms: f64,
    pub hours: Vec<HourPressure>,
}

pub(crate) fn stage_label(stage: &str) -> &str {
    match stage {
        "plan" => "plan",
        "implement" => "implement",
        "check" => "local check",
        "check-fix" => "check fixes",
        "mob-review" => "mob review",
        "review-fix" => "review fixes",
        "pr" => "PR",
        "ci" => "CI",
        "ci-fix" => "CI fixes",
        "ai-review" => "AI review",
        "ai-fix" => "AI fixes",
        "human-review" => "human review",
        "human-fix" => "human fixes",
        "sync-main" => "sync main",
        "mergeable" => "mergeable",
        "merged" => "merged",
        other => other,
    }
}

const fn column<T>(
    id: &'static str,
    label: &'static str,
    kind: Kind,
    value: fn(&T) -> Option<Cell>,
) -> Column<T> {
    Column {
        id,
        label,
        kind,
        starts_asc: false,
        value,
    }
}

fn tokens_of(stage: &StageTally) -> f64 {
    stage.input_tokens + stage.output_tokens + stage.subagent_tokens
}

fn stage_cost(stage: &StageTally) -> f64 {
    stage.cost_usd + stage.subagent_cost_usd
}

pub(crate) const STAGE_COLUMNS: [Column<StageTally>; 9] = [
    column("stage", "stage", Kind::Text, |row| {
        Some(Cell::Text(stage_label(&row.stage).to_owned()))
    }),
    column("in", "in", Kind::Number, |row| {
        Some(Cell::Float(row.entries))
    }),
    column("wall", "wall", Kind::Number, |row| {
        Some(Cell::Float(row.wall_ms))
    }),
    column("turns", "turns", Kind::Number, |row| {
        Some(Cell::Float(row.turns))
    }),
    column("turn time", "turn time", Kind::Number, |row| {
        Some(Cell::Float(row.turn_ms))
    }),
    column("tokens", "tokens", Kind::Number, |row| {
        Some(Cell::Float(tokens_of(row)))
    }),
    column("cost", "cost", Kind::Number, |row| {
        Some(Cell::Float(stage_cost(row)))
    }),
    column("checks", "checks", Kind::Number, |row| {
        Some(Cell::Float(row.checks))
    }),
    column("wait", "wait", Kind::Number, |row| {
        Some(Cell::Float(row.external_wait_ms))
    }),
];

pub(crate) const TASK_COLUMNS: [Column<TaskRow>; 5] = [
    column("workspace", "workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("left", "left", Kind::Number, |row| {
        Some(Cell::Float(row.left))
    }),
    column("blocked", "blocked", Kind::Number, |row| {
        Some(Cell::Float(row.blocked))
    }),
    column("met", "AC met", Kind::Number, |row| {
        Some(Cell::Float(row.acs_met))
    }),
    column("skipped", "skipped", Kind::Number, |row| {
        Some(Cell::Float(row.acs_skipped))
    }),
];

/// One line per workspace: `ws  left 3  blocked 1  AC 2/5 · 1 skipped  (removed)`.
pub(crate) fn task_lines(rows: &[TaskRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let skipped = if row.acs_skipped > 0.0 {
                format!(" · {} skipped", js_str(row.acs_skipped))
            } else {
                String::new()
            };
            let removed = if row.removed { "  (removed)" } else { "" };

            format!(
                "{}  left {}  blocked {}  AC {}/{}{skipped}{removed}",
                pad_end(&head(&pad_end(&row.ws, 28), 28), 28),
                pad_start(&js_str(row.left), 3),
                pad_start(&js_str(row.blocked), 3),
                js_str(row.acs_met),
                js_str(row.acs_met + row.acs_open),
            )
        })
        .collect()
}

pub(crate) const RECLAIM_COLUMNS: [Column<ReclaimRow>; 6] = [
    column("workspace", "workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("reclaims", "reclaims", Kind::Number, |row| {
        Some(Cell::Float(row.count))
    }),
    column("cpu", "cpu", Kind::Number, |row| Some(Cell::Float(row.cpu))),
    column("memory", "memory", Kind::Number, |row| {
        Some(Cell::Float(row.memory))
    }),
    column("asleep", "asleep", Kind::Number, |row| {
        Some(Cell::Float(row.slept_ms))
    }),
    column("last", "last", Kind::Number, |row| {
        Some(Cell::Float(row.last_at))
    }),
];

pub(crate) const PR_COLUMNS: [Column<PrRow>; 7] = [
    column("pr", "pr", Kind::Text, |row| {
        Some(Cell::Text(format!(
            "{}#{:0>6}",
            row.repo,
            js_str(row.number)
        )))
    }),
    column("state", "state", Kind::Text, |row| {
        Some(Cell::Text(row.state.clone()))
    }),
    column("workspace", "workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("turns", "turns", Kind::Number, |row| {
        Some(Cell::Float(row.turns))
    }),
    column("cost", "cost", Kind::Number, |row| {
        row.cost_usd.map(Cell::Float)
    }),
    column("reruns", "reruns", Kind::Number, |row| {
        Some(Cell::Float(row.check_reruns))
    }),
    column("open→merge", "open→merge", Kind::Number, |row| {
        row.open_to_merge_ms.map(Cell::Float)
    }),
];

pub(crate) const CYCLE_COLUMNS: [Column<CycleRow>; 5] = [
    column("workspace", "workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("first commit", "first commit", Kind::Number, |row| {
        row.to_first_commit_ms.map(Cell::Float)
    }),
    column("pr", "→PR", Kind::Number, |row| {
        row.to_pr_ms.map(Cell::Float)
    }),
    column("merge", "→merge", Kind::Number, |row| {
        row.to_merge_ms.map(Cell::Float)
    }),
    column("total", "total", Kind::Number, |row| {
        row.total_ms.map(Cell::Float)
    }),
];

pub(crate) const IDLE_COLUMNS: [Column<IdleWorkspace>; 2] = [
    column("workspace", "workspace", Kind::Text, |row| {
        Some(Cell::Text(row.ws.clone()))
    }),
    column("idle", "idle", Kind::Number, |row| {
        Some(Cell::Float(row.idle_days))
    }),
];

/// One line per stage: entries, wall time and its share, turns, tokens, cost, checks and the time spent waiting on others.
pub(crate) fn stage_table_lines(stages: &[StageTally]) -> Vec<String> {
    let wall: f64 = stages.iter().map(|stage| stage.wall_ms).sum();

    stages
        .iter()
        .map(|stage| {
            let cost = stage_cost(stage);
            let reentries = if stage.reentries > 0.0 {
                format!(" (+{})", js_str(stage.reentries))
            } else {
                "     ".to_owned()
            };
            let spent = if cost > 0.0 {
                format!("  {}", format_usd(cost))
            } else {
                String::new()
            };
            let checks = if stage.checks > 0.0 {
                let failed = if stage.check_failures > 0.0 {
                    format!(" ({} failed)", js_str(stage.check_failures))
                } else {
                    String::new()
                };

                format!(
                    "  {} check{}{failed}",
                    js_str(stage.checks),
                    if stage.checks.total_cmp(&1.0).is_eq() {
                        ""
                    } else {
                        "s"
                    }
                )
            } else {
                String::new()
            };

            format!(
                "{} {}{reentries} {} {}  {} turns {}  {} tok{spent}{checks}  wait {}",
                pad_end(stage_label(&stage.stage), 13),
                pad_start(&format!("{}×", js_str(stage.entries)), 4),
                pad_start(&duration(stage.wall_ms), 7),
                pad_start(&pct(stage.wall_ms, wall), 5),
                pad_start(&js_str(stage.turns), 4),
                pad_start(&duration(stage.turn_ms), 7),
                pad_start(&format_tokens(tokens_of(stage)), 6),
                duration(stage.external_wait_ms),
            )
        })
        .collect()
}

/// One line per workspace: `ws  3 reclaims (2 cpu, 1 memory) · 2 asleep 7m · 1 reniced  last: kill nx`.
pub(crate) fn reclaim_lines(rows: &[ReclaimRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let mut parts = Vec::new();

            if row.slept > 0.0 {
                parts.push(format!(
                    "{} asleep {}m",
                    js_str(row.slept),
                    js_str(round_js(row.slept_ms / 60_000.0))
                ));
            }

            if row.reniced > 0.0 {
                parts.push(format!("{} reniced", js_str(row.reniced)));
            }

            let extra = if parts.is_empty() {
                String::new()
            } else {
                format!(" · {}", parts.join(", "))
            };

            format!(
                "{} {} reclaim{} ({} cpu, {} memory){extra}  last: {}",
                pad_end(&head(&pad_end(&row.ws, 28), 28), 28),
                pad_start(&js_str(row.count), 3),
                if row.count.total_cmp(&1.0).is_eq() {
                    " "
                } else {
                    "s"
                },
                js_str(row.cpu),
                js_str(row.memory),
                head(&row.last, 60),
            )
        })
        .collect()
}

fn span(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_owned(), duration)
}

/// Plain-text lines for the PR rows.
pub(crate) fn pr_lines(rows: &[PrRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let cost = row
                .cost_usd
                .map_or_else(|| "n/a".to_owned(), |usd| format!("${}", to_fixed(usd, 2)));
            let unpriced = if row.unpriced_turns > 0.0 {
                format!(" (+{} unpriced)", js_str(row.unpriced_turns))
            } else {
                String::new()
            };

            format!(
                "{}#{} {} {}: {} turns, cost {cost}{unpriced}, reruns {}, commits after open {}; open→green {}, green→merge {}, open→merge {}; review wait {}, resolve {}",
                row.repo,
                js_str(row.number),
                pad_end(&row.state, 6),
                row.ws,
                js_str(row.turns),
                js_str(row.check_reruns),
                row.commits_after_open.map_or_else(|| "n/a".to_owned(), js_str),
                span(row.open_to_green_ms),
                span(row.green_to_merge_ms),
                span(row.open_to_merge_ms),
                span(row.review_wait_ms),
                span(row.review_resolve_ms),
            )
        })
        .collect()
}

/// Plain-text lines for the cycle rows.
pub(crate) fn cycle_lines(rows: &[CycleRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            let items = if row.items.is_empty() {
                String::new()
            } else {
                format!(" ({})", row.items.join(", "))
            };

            format!(
                "{}{items}: created→first commit {}, →PR {}, →merge {}, total {}",
                row.ws,
                span(row.to_first_commit_ms),
                span(row.to_pr_ms),
                span(row.to_merge_ms),
                span(row.total_ms),
            )
        })
        .collect()
}

fn heavy_wait(waits: &WaitsMs) -> f64 {
    waits.heavy + waits.head_of_line
}

fn wait_cause_text(pressure: &CheckPressure) -> String {
    let waits = pressure.waits_ms;
    let mut causes: Vec<(&str, f64)> = [
        ("queue order", waits.queue),
        ("behind a waiting heavy check", waits.head_of_line),
        ("max-parallel", waits.parallel),
        ("heavy slot (heavy-max-parallel)", waits.heavy),
        ("load", waits.load),
        ("CPU", waits.cpu),
        ("queue bookkeeping", waits.overhead),
        ("detached run's inherited wait", waits.detached),
    ]
    .into_iter()
    .filter(|(_, ms)| *ms > 0.0)
    .collect();

    causes.sort_by(|(_, first), (_, second)| second.total_cmp(first));

    let rest = [
        ("unattributed", pressure.unattributed_ms),
        ("recorded before causes", pressure.untracked_ms),
    ];

    causes
        .into_iter()
        .chain(rest.into_iter().filter(|(_, ms)| *ms > 0.0))
        .map(|(label, ms)| format!("{label} {}", duration(ms)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Plain-text check queue pressure by hour.
pub(crate) fn pressure_lines(pressure: &CheckPressure) -> Vec<String> {
    if pressure.runs <= 0.0 {
        return Vec::new();
    }

    let split = pressure.max_parallel.map_or_else(
        || "; set check-queue.max-parallel for the cap/gate split".to_owned(),
        |cap| {
            format!(
                "; cap (max-parallel {}) {}, gate (load/CPU/order) {}",
                js_str(cap),
                duration(pressure.cap_ms),
                duration(pressure.gate_ms)
            )
        },
    );
    let mut lines = vec![format!(
        "queue: {} runs, {} waited {}, deepest queue {}{split}",
        js_str(pressure.runs),
        js_str(pressure.waited),
        duration(pressure.queued_ms),
        js_str(pressure.max_depth),
    )];
    let causes = wait_cause_text(pressure);

    if !causes.is_empty() {
        lines.push(format!("wait by cause: {causes}"));
    }

    for hour in &pressure.hours {
        let depth = if hour.waited > 0.0 {
            to_fixed(hour.depth_sum / hour.waited, 1)
        } else {
            "0".to_owned()
        };
        let cap = if pressure.max_parallel.is_some() {
            format!(
                " cap {} gate {}",
                duration(hour.cap_ms),
                duration(hour.gate_ms)
            )
        } else {
            String::new()
        };
        let held = heavy_wait(&hour.waits_ms);
        let heavy = if held > 0.0 {
            format!(" heavy-held {}", duration(held))
        } else {
            String::new()
        };

        lines.push(format!(
            "  {:0>2}h {} runs {} waited {} depth {depth} (max {}){cap}{heavy}",
            js_str(hour.hour),
            pad_start(&js_str(hour.runs), 4),
            pad_start(&js_str(hour.waited), 4),
            pad_start(&duration(hour.queued_ms), 8),
            js_str(hour.max_depth),
        ));
    }

    lines
}
