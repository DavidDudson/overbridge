//! The dashboard: totals, where Claude's time went, tokens, cost and the top tools, Bash kinds, checks and skills (`src/perf-views.ts`).

use std::collections::BTreeMap;

use ob_history::num::{js_str, round_js, to_f64, to_fixed};
use ob_table::{Cell, Column, Kind, locale_cmp, mark_cell};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, colorize, dim, fit};
use serde::Deserialize;

use crate::dash_builder::{Builder, DashTable, DashboardExtra, Table};
use crate::dash_sections::extra_sections;
use crate::fmt::{duration, format_tokens, format_usd, pct};
use crate::frame::{ViewFrame, footer_row};
use crate::human::{HumanStats, human_lines};
use crate::text::{head, pad_end, pad_start};

/// Rows the dashboard frame uses besides its body: top border, legend, bottom border.
const DASHBOARD_CHROME: usize = 3;

const BAR_WIDTH_CELLS: usize = 20;

const LEGEND: &str = "j/k scroll   g/G ends   </> column   tab table   v view   S asc/desc   r reload   q quit   w window";

/// How often and how long.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Tally {
    pub count: f64,
    pub ms: f64,
}

/// Check runs of one group.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GroupTally {
    pub count: f64,
    pub ms: f64,
    pub failed: f64,
    pub queued_ms: f64,
}

/// Token counts of a summary.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Tokens {
    pub input: f64,
    pub output: f64,
    pub cache_create: f64,
    pub cache_read: f64,
    pub thinking: f64,
    pub calls: f64,
    pub turns: f64,
    pub peak_context: f64,
    pub context_sum: f64,
    pub sidechain_calls: f64,
}

/// What the turns cost, over the turns that could be priced.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cost {
    pub usd: f64,
    pub priced: f64,
    pub unpriced: f64,
}

/// Compactions of the context.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Compaction {
    pub count: f64,
    pub auto: f64,
    pub manual: f64,
    pub before_sum: f64,
    pub after_sum: f64,
    pub measured: f64,
    pub gap_turns: f64,
    pub gaps: f64,
}

/// Subagent runs, their time, tokens and cost.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subagents {
    pub count: f64,
    pub ms: f64,
    pub measured: f64,
    pub tokens: Tokens,
    pub cost: Cost,
}

/// What the turns that invoked a skill spent.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SkillCost {
    pub turns: f64,
    pub tokens: f64,
    pub usd: f64,
    pub priced: f64,
}

/// The folded history of the window (`Summary`), the parts the dashboard draws.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Summary {
    pub sessions: f64,
    pub turns: f64,
    pub turn_ms: f64,
    pub model_ms: f64,
    pub tool_ms: f64,
    pub permission_ms: f64,
    pub permissions: f64,
    pub question_ms: f64,
    pub questions: f64,
    pub human: Option<HumanStats>,
    pub blocked_ms: f64,
    pub idle_ms: f64,
    pub away_ms: f64,
    pub tool_calls: f64,
    pub max_calls_per_turn: f64,
    pub tools: BTreeMap<String, Tally>,
    pub bash: BTreeMap<String, Tally>,
    pub skills: BTreeMap<String, Tally>,
    pub checks: BTreeMap<String, Tally>,
    pub groups: BTreeMap<String, GroupTally>,
    pub tokens: Tokens,
    pub cost: Cost,
    pub compaction: Option<Compaction>,
    pub subagents: Option<Subagents>,
    pub skill_tokens: BTreeMap<String, SkillCost>,
}

/// The dashboard's lines and the tables in them, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardView {
    pub lines: Vec<String>,
    pub tables: Vec<DashTable>,
}

pub(crate) type Named = (String, Tally);
pub(crate) type NamedGroup = (String, GroupTally);
pub(crate) type NamedSkill = (String, SkillCost);

const fn text_column<T>(id: &'static str, value: fn(&T) -> Option<Cell>) -> Column<T> {
    Column {
        id,
        label: id,
        kind: Kind::Text,
        starts_asc: false,
        value,
    }
}

const fn number_column<T>(id: &'static str, value: fn(&T) -> Option<Cell>) -> Column<T> {
    Column {
        id,
        label: id,
        kind: Kind::Number,
        starts_asc: false,
        value,
    }
}

pub(crate) fn mean_of(tally: &Tally) -> f64 {
    if tally.count > 0.0 {
        tally.ms / tally.count
    } else {
        0.0
    }
}

pub(crate) const TALLY_COLUMNS: [Column<Named>; 5] = [
    text_column("name", |row| Some(Cell::Text(row.0.clone()))),
    number_column("calls", |row| Some(Cell::Float(row.1.count))),
    number_column("time", |row| Some(Cell::Float(row.1.ms))),
    number_column("share", |row| Some(Cell::Float(row.1.ms))),
    number_column("mean", |row| Some(Cell::Float(mean_of(&row.1)))),
];

pub(crate) const CHECK_COLUMNS: [Column<NamedGroup>; 6] = [
    text_column("name", |row| Some(Cell::Text(row.0.clone()))),
    number_column("runs", |row| Some(Cell::Float(row.1.count))),
    number_column("time", |row| Some(Cell::Float(row.1.ms))),
    number_column("mean", |row| {
        Some(Cell::Float(mean_of(&Tally {
            count: row.1.count,
            ms: row.1.ms,
        })))
    }),
    number_column("failed", |row| Some(Cell::Float(row.1.failed))),
    number_column("queued", |row| Some(Cell::Float(row.1.queued_ms))),
];

pub(crate) const SKILL_COLUMNS: [Column<Named>; 2] = [
    text_column("name", |row| Some(Cell::Text(row.0.clone()))),
    number_column("runs", |row| Some(Cell::Float(row.1.count))),
];

pub(crate) const SKILL_TOKEN_COLUMNS: [Column<NamedSkill>; 4] = [
    text_column("name", |row| Some(Cell::Text(row.0.clone()))),
    number_column("turns", |row| Some(Cell::Float(row.1.turns))),
    number_column("tokens", |row| Some(Cell::Float(row.1.tokens))),
    number_column("cost", |row| {
        (row.1.priced > 0.0).then_some(Cell::Float(row.1.usd))
    }),
];

/// A bar `BAR_WIDTH_CELLS` cells wide filled to `part` of `whole`.
fn bar(part: f64, whole: f64) -> String {
    let filled = if whole > 0.0 {
        round_js(part.min(whole) / whole * 20.0)
    } else {
        0.0
    };
    let cells =
        (0..BAR_WIDTH_CELLS).filter(|index| to_f64(i64::try_from(*index).unwrap_or(0)) < filled);
    let full = cells.count();

    format!(
        "{}{}",
        "█".repeat(full),
        "░".repeat(BAR_WIDTH_CELLS.saturating_sub(full))
    )
}

fn counted(count: f64, word: &str) -> String {
    format!(
        "{} {word}{}",
        js_str(count),
        if count.total_cmp(&1.0).is_eq() {
            ""
        } else {
            "s"
        }
    )
}

/// `$1.23` plus a note when some turns had no price; `n/a` when none had.
pub(crate) fn cost_label(cost: &Cost) -> String {
    if cost.priced <= 0.0 {
        "n/a".to_owned()
    } else if cost.unpriced > 0.0 {
        format!(
            "{} (+{} unpriced)",
            format_usd(cost.usd),
            js_str(cost.unpriced)
        )
    } else {
        format_usd(cost.usd)
    }
}

pub(crate) fn context_tokens(tokens: &Tokens) -> f64 {
    tokens.input + tokens.cache_create + tokens.cache_read
}

/// The share of the context read from the cache, in percent; none when nothing was read.
pub(crate) fn hit_pct(tokens: &Tokens) -> Option<f64> {
    let all = context_tokens(tokens);

    (all > 0.0).then(|| tokens.cache_read / all * 100.0)
}

/// The mean context of a turn.
pub(crate) fn mean_context(tokens: &Tokens) -> f64 {
    if tokens.turns > 0.0 {
        tokens.context_sum / tokens.turns
    } else {
        0.0
    }
}

/// The mean cost of a priced turn.
pub(crate) fn usd_per_turn(cost: &Cost) -> Option<f64> {
    (cost.priced > 0.0).then(|| cost.usd / cost.priced)
}

/// The mean context before and after a measured compaction.
pub(crate) fn compaction_means(compaction: &Compaction) -> (Option<f64>, Option<f64>) {
    let mean = |sum: f64| (compaction.measured > 0.0).then(|| sum / compaction.measured);

    (mean(compaction.before_sum), mean(compaction.after_sum))
}

/// The mean turns from one compaction to the next; none before a second one.
pub(crate) fn turns_between(compaction: &Compaction) -> Option<f64> {
    (compaction.gaps > 0.0).then(|| compaction.gap_turns / compaction.gaps)
}

/// Every token a subagent run read or wrote.
pub(crate) fn subagent_tokens(agents: &Subagents) -> f64 {
    context_tokens(&agents.tokens) + agents.tokens.output
}

fn token_lines(tokens: &Tokens) -> [String; 2] {
    let hit =
        hit_pct(tokens).map_or_else(|| "n/a".to_owned(), |pct| format!("{}%", to_fixed(pct, 1)));
    let mean = mean_context(tokens);
    let sidechain = if tokens.sidechain_calls > 0.0 {
        format!(", {} by subagents", js_str(tokens.sidechain_calls))
    } else {
        String::new()
    };

    [
        format!(
            "  tokens   in {}  out {} (thinking {})  cache write {}  cache read {}  hit rate {hit}",
            format_tokens(tokens.input),
            format_tokens(tokens.output),
            format_tokens(tokens.thinking),
            format_tokens(tokens.cache_create),
            format_tokens(tokens.cache_read),
        ),
        format!(
            "  context  mean {} per turn, peak {}; {} in {}{sidechain}",
            format_tokens(mean),
            format_tokens(tokens.peak_context),
            counted(tokens.calls, "API call"),
            counted(tokens.turns, "turn"),
        ),
    ]
}

/// Cost, compaction and subagent lines; none when there is nothing to say.
fn extra_lines(summary: &Summary) -> Vec<String> {
    let mut lines = Vec::new();
    let cost = &summary.cost;

    if cost.priced + cost.unpriced > 0.0 {
        let per_turn = usd_per_turn(cost).map_or_else(String::new, |usd| {
            format!(", ${} per priced turn", to_fixed(usd, 3))
        });

        lines.push(format!(
            "  cost     {} over {}{per_turn}",
            cost_label(cost),
            counted(cost.priced + cost.unpriced, "turn")
        ));
    }

    if let Some(compaction) = summary.compaction.filter(|found| found.count > 0.0) {
        let mean = |found: Option<f64>| found.map_or_else(|| "n/a".to_owned(), format_tokens);
        let (before, after) = compaction_means(&compaction);
        let gap = turns_between(&compaction).map_or_else(
            || "no gap yet".to_owned(),
            |turns| format!("{} turns between", to_fixed(turns, 1)),
        );

        lines.push(format!(
            "  compact  {}× ({} auto, {} manual), context {} → {} mean, {gap}",
            js_str(compaction.count),
            js_str(compaction.auto),
            js_str(compaction.manual),
            mean(before),
            mean(after),
        ));
    }

    if let Some(agents) = summary.subagents.filter(|found| found.count > 0.0) {
        lines.push(format!(
            "  subagent {}, {} (side by side), {} tokens over {} measured, cost {}",
            counted(agents.count, "run"),
            duration(agents.ms),
            format_tokens(subagent_tokens(&agents)),
            js_str(agents.measured),
            cost_label(&agents.cost),
        ));
    }

    lines
}

/// Every check run of the summary, added up.
pub(crate) fn check_total(summary: &Summary) -> Tally {
    summary
        .checks
        .values()
        .fold(Tally::default(), |sum, tally| Tally {
            count: sum.count + tally.count,
            ms: sum.ms + tally.ms,
        })
}

/// The time the split of Claude's time is a share of.
pub(crate) fn active_ms(summary: &Summary) -> f64 {
    summary.model_ms + summary.tool_ms + summary.blocked_ms + summary.idle_ms
}

/// Skills by the tokens they spent, most first.
pub(crate) fn by_tokens(summary: &Summary) -> Vec<NamedSkill> {
    let mut rows: Vec<NamedSkill> = summary
        .skill_tokens
        .iter()
        .map(|(name, cost)| (name.clone(), *cost))
        .collect();

    rows.sort_by(|(first_name, first), (second_name, second)| {
        second
            .tokens
            .total_cmp(&first.tokens)
            .then_with(|| locale_cmp(first_name, second_name))
    });

    rows
}

/// Check groups by their time, most first.
pub(crate) fn by_group_ms(summary: &Summary) -> Vec<NamedGroup> {
    let mut groups: Vec<NamedGroup> = summary
        .groups
        .iter()
        .map(|(name, group)| (name.clone(), *group))
        .collect();

    groups.sort_by(|(first_name, first), (second_name, second)| {
        second
            .ms
            .total_cmp(&first.ms)
            .then_with(|| locale_cmp(first_name, second_name))
    });

    groups
}

/// Skills by their runs, most first; equal runs by time.
pub(crate) fn by_runs(summary: &Summary) -> Vec<Named> {
    let mut skills = by_ms(&summary.skills);

    skills.sort_by(|(_, first), (_, second)| second.count.total_cmp(&first.count));

    skills
}

pub(crate) fn by_ms(map: &BTreeMap<String, Tally>) -> Vec<Named> {
    let mut rows: Vec<Named> = map
        .iter()
        .map(|(name, tally)| (name.clone(), *tally))
        .collect();

    rows.sort_by(|(first_name, first), (second_name, second)| {
        second
            .ms
            .total_cmp(&first.ms)
            .then_with(|| second.count.total_cmp(&first.count))
            .then_with(|| locale_cmp(first_name, second_name))
    });

    rows
}

/// One stat row: name, count, total time, share of `total` and mean.
fn tally_row(name: &str, tally: &Tally, total: f64) -> String {
    format!(
        "  {} {} {} {} {}",
        pad_end(&head(name, 18), 18),
        pad_start(&js_str(tally.count), 6),
        pad_start(&duration(tally.ms), 8),
        pad_start(&pct(tally.ms, total), 6),
        pad_start(&duration(mean_of(tally)), 8),
    )
}

fn totals_section(builder: &mut Builder<'_>, summary: &Summary, workspaces: usize, checks: Tally) {
    builder.lines.push(bold("Totals"));
    builder.lines.push(format!(
        "  {} · {} · {} · {} in turns · {} ({})",
        counted(to_f64(i64::try_from(workspaces).unwrap_or(0)), "workspace"),
        counted(summary.sessions, "session start"),
        counted(summary.turns, "turn"),
        duration(summary.turn_ms),
        counted(checks.count, "check run"),
        duration(checks.ms),
    ));
    builder.lines.push(String::new());
}

fn time_section(builder: &mut Builder<'_>, summary: &Summary, active: f64) {
    builder.lines.push(bold("Where Claude's time went"));

    for (name, ms) in [
        ("model", summary.model_ms),
        ("tools", summary.tool_ms),
        ("permission", summary.permission_ms),
        ("question", summary.question_ms),
        ("idle", summary.idle_ms),
    ] {
        builder.lines.push(format!(
            "  {} {} {} {}",
            pad_end(name, 11),
            bar(ms, active),
            pad_start(&pct(ms, active), 6),
            pad_start(&duration(ms), 8),
        ));
    }

    for line in summary.human.iter().flat_map(human_lines) {
        builder.lines.push(dim(&format!("  {line}")));
    }

    builder.lines.push(dim(&format!(
        "  blocked on the user: permission + question = {} ({}, {}); idle: turn over, waiting for more work",
        duration(summary.blocked_ms),
        counted(summary.permissions, "prompt"),
        counted(summary.questions, "question"),
    )));

    if summary.away_ms > 0.0 {
        builder.lines.push(dim(&format!(
            "  away {} (gaps over 30m, not counted)",
            duration(summary.away_ms)
        )));
    }

    let per_turn = if summary.turns > 0.0 {
        to_fixed(summary.tool_calls / summary.turns, 1)
    } else {
        "0".to_owned()
    };

    builder.lines.push(dim(&format!(
        "  {}, {per_turn} per turn, most {} in one turn",
        counted(summary.tool_calls, "tool call"),
        js_str(summary.max_calls_per_turn),
    )));
}

fn cost_section(builder: &mut Builder<'_>, summary: &Summary) {
    if summary.tokens.calls > 0.0 {
        builder.lines.push(String::new());
        builder.lines.push(bold("Tokens"));
        builder.lines.extend(token_lines(&summary.tokens));
    }

    let more = extra_lines(summary);

    if !more.is_empty() {
        builder.lines.push(String::new());
        builder.lines.push(bold("Cost, compaction, subagents"));
        builder.lines.extend(more);
    }
}

fn skill_tokens_section(builder: &mut Builder<'_>, summary: &Summary) {
    let rows = by_tokens(summary);

    if rows.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    for (name, cost) in builder
        .open(
            Table {
                id: "skill tokens",
                title: "Top skills by tokens",
                limit: 8,
            },
            &SKILL_TOKEN_COLUMNS,
            &rows,
        )
        .0
    {
        let spent = if cost.priced > 0.0 {
            pad_start(&format_usd(cost.usd), 8)
        } else {
            "     n/a".to_owned()
        };

        builder.lines.push(format!(
            "  {} {} turns {} tokens {spent}",
            pad_end(&head(&name, 28), 28),
            pad_start(&js_str(cost.turns), 4),
            pad_start(&format_tokens(cost.tokens), 7),
        ));
    }
}

fn tools_section(builder: &mut Builder<'_>, summary: &Summary) {
    let tools = by_ms(&summary.tools);
    let total: f64 = tools.iter().map(|(_, tally)| tally.ms).sum();

    builder.lines.push(String::new());

    let (rows, state) = builder.open(
        Table {
            id: "tools",
            title: "Time in each tool",
            limit: 10,
        },
        &TALLY_COLUMNS,
        &tools,
    );
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, state, id, false);

    if tools.is_empty() {
        builder.lines.push(dim("  none yet"));
    } else {
        builder.lines.push(dim(&format!(
            "  {} {} {} {} {}",
            mark("tool", pad_end("tool", 18), "name"),
            mark("calls", pad_start("calls", 6), "calls"),
            mark("time", pad_start("time", 8), "time"),
            mark("share", pad_start("share", 6), "share"),
            mark("mean", pad_start("mean", 8), "mean"),
        )));
    }

    for (name, tally) in rows {
        builder.lines.push(tally_row(&name, &tally, total));
    }
}

fn bash_section(builder: &mut Builder<'_>, summary: &Summary) {
    let bash = by_ms(&summary.bash);

    if bash.is_empty() {
        return;
    }

    builder.lines.push(String::new());
    let total: f64 = bash.iter().map(|(_, tally)| tally.ms).sum();
    let (rows, _) = builder.open(
        Table {
            id: "bash",
            title: "Bash by kind",
            limit: usize::MAX,
        },
        &TALLY_COLUMNS,
        &bash,
    );

    for (kind, tally) in rows {
        builder.lines.push(tally_row(&kind, &tally, total));
    }
}

fn checks_section(builder: &mut Builder<'_>, summary: &Summary, check_ms: f64) {
    let groups = by_group_ms(summary);

    if groups.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    for (name, group) in builder
        .open(
            Table {
                id: "checks",
                title: "Checks",
                limit: 6,
            },
            &CHECK_COLUMNS,
            &groups,
        )
        .0
    {
        let failed = if group.failed > 0.0 {
            colorize(&format!("  {} failed", js_str(group.failed)), Color::Red)
        } else {
            String::new()
        };
        let queued = if group.queued_ms > 0.0 {
            dim(&format!("  queued {}", duration(group.queued_ms)))
        } else {
            String::new()
        };

        builder.lines.push(format!(
            "{}{failed}{queued}",
            tally_row(
                &name,
                &Tally {
                    count: group.count,
                    ms: group.ms
                },
                check_ms
            )
        ));
    }
}

fn skills_section(builder: &mut Builder<'_>, summary: &Summary) {
    let skills = by_runs(summary);

    if skills.is_empty() {
        return;
    }

    builder.lines.push(String::new());

    for (name, tally) in builder
        .open(
            Table {
                id: "skills",
                title: "Skills",
                limit: 8,
            },
            &SKILL_COLUMNS,
            &skills,
        )
        .0
    {
        builder.lines.push(format!(
            "  {} {}×",
            pad_end(&head(&name, 32), 32),
            pad_start(&js_str(tally.count), 4),
        ));
    }
}

/// The dashboard as lines (colour aside) and its sortable tables: totals, where Claude's time went, tokens, cost, then the top tools, Bash kinds, checks and skills.
#[must_use]
pub fn dashboard_view(
    summary: &Summary,
    workspaces: usize,
    extra: DashboardExtra<'_>,
) -> DashboardView {
    let checks = check_total(summary);
    let mut builder = Builder {
        lines: Vec::new(),
        tables: Vec::new(),
        extra,
    };

    if summary.turns == 0.0
        && summary.sessions == 0.0
        && summary.tool_ms == 0.0
        && checks.count == 0.0
        && builder.extra.commands.is_empty()
        && builder.extra.stages.is_empty()
        && builder.extra.tasks.is_empty()
        && builder.extra.reclaims.is_empty()
        && builder.extra.denials.is_empty()
    {
        return DashboardView {
            lines: vec![dim("no history yet. It fills as Claude and checks run")],
            tables: Vec::new(),
        };
    }

    let active = active_ms(summary);

    totals_section(&mut builder, summary, workspaces, checks);
    time_section(&mut builder, summary, active);
    cost_section(&mut builder, summary);
    skill_tokens_section(&mut builder, summary);
    tools_section(&mut builder, summary);
    bash_section(&mut builder, summary);
    checks_section(&mut builder, summary, checks.ms);
    skills_section(&mut builder, summary);
    extra_sections(&mut builder);

    DashboardView {
        lines: builder.lines,
        tables: builder.tables,
    }
}

/// The dashboard's `lines` as screen rows, scrolled by `offset`.
#[must_use]
pub fn render_dashboard(lines: &[String], offset: usize, frame: &ViewFrame<'_>) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(DASHBOARD_CHROME).max(1);
    let mut rows = vec![box_top(
        &format!("Stats dashboard · {}", frame.window_label),
        frame.width,
    )];

    for index in 0..body {
        rows.push(box_row(&fit(
            lines
                .get(offset.saturating_add(index))
                .map_or("", String::as_str),
            inner,
        )));
    }

    rows.push(footer_row(frame.message, LEGEND, inner));
    rows.push(box_bottom(
        frame.width,
        &format!("{} lines", lines.len()),
        Color::Yellow,
    ));

    rows
}

/// Longest dashboard scroll for a height, so the pane can clamp the offset.
#[must_use]
pub fn dashboard_max_offset(line_count: usize, height: usize) -> usize {
    line_count.saturating_sub(height.saturating_sub(DASHBOARD_CHROME).max(1))
}
