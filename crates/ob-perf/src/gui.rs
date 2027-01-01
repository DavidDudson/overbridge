//! Rows are ordered by the functions the pane draws with, so GUI and pane agree.

use ob_proto::gui::perf::{
    MAX_ROWS, Perf, PerfCall, PerfCheckGroup, PerfCommand, PerfCompaction, PerfControl, PerfCost,
    PerfCycle, PerfDashboard, PerfDenial, PerfError, PerfErrorOp, PerfHour, PerfHuman, PerfIdle,
    PerfLimit, PerfLimits, PerfMachine, PerfMarks, PerfPicks, PerfPr, PerfPressure, PerfProc,
    PerfProcGroup, PerfReclaim, PerfRepo, PerfRepoGroup, PerfSkill, PerfStage, PerfStat,
    PerfSubagent, PerfSubagents, PerfSummary, PerfTally, PerfThreshold, PerfTokens, PerfUsage,
    PerfWaits, PerfWorkspace, ProcKind, Procs,
};
use ob_proto::gui::{CostBreakdown, Figure};
use serde::Deserialize;

use num_traits::ToPrimitive as _;

use crate::commands::{COMMAND_COLUMNS, mean_ctx};
use crate::dash_builder::default_order;
use crate::dash_rows::{CYCLE_COLUMNS, IDLE_COLUMNS, PR_COLUMNS, RECLAIM_COLUMNS, STAGE_COLUMNS};
use crate::dash_sections::by_worst_run;
use crate::dashboard::{
    CHECK_COLUMNS, SKILL_COLUMNS, SKILL_TOKEN_COLUMNS, TALLY_COLUMNS, active_ms, by_group_ms,
    by_ms, by_runs, by_tokens, cache_tokens, check_total, compaction_means, hit_pct, mean_context,
    mean_of, subagent_tokens, turns_between, usd_per_turn,
};
use crate::human::mean_chars;
use crate::marks;
use crate::procs::{by_cpu, note, sort_groups};
use crate::sessions::top_groups;
use crate::{
    CallRow, CheckPressure, CommandRow, CommandSource, Compaction, Cost, CycleRow, DenialRow,
    ErrorRow, GroupKind, HumanStats, IdleWorkspace, LimitStats, LimitsView, MachineView,
    PROC_DEFAULT, PrRow, ProcNode, REPO_DEFAULT, ReclaimRow, RepoSummary, StageTally, Stat,
    Subagents, Summary, Tally, Tokens, UsageGroup, UsageRow, UsageSnapshot, Views,
    WORKSPACE_DEFAULT, WaitsMs, Window, WorkspaceSummary, list_commands, list_denials, list_errors,
    list_repos, list_sessions, list_usage,
};

// used when `perf.json` names none
const IDLE_DAYS: f64 = 7.0;

#[derive(Debug, Default, Deserialize)]
pub struct Input {
    pub window: String,
    #[serde(default)]
    pub views: Views,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub thresholds: Vec<PerfThreshold>,
    #[serde(default)]
    pub controls: Option<Vec<PerfControl>>,
    #[serde(default)]
    pub picks: Option<PerfPicks>,
    #[serde(default, rename = "costTotals")]
    pub cost_totals: Option<CostBreakdown>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ProcsInput {
    #[serde(default)]
    pub snapshot: Option<UsageSnapshot>,
    #[serde(default)]
    pub problem: Option<String>,
}

fn opt(value: Option<f64>) -> Option<Figure> {
    value.map(Figure::from)
}

fn all<Row, Out>(rows: &[Row], make: impl Fn(&Row) -> Out) -> Vec<Out> {
    rows.iter().map(make).collect()
}

/// The first rows in the ranking, so a reply stays under the window's size limit.
fn capped<Row, Out>(rows: &[Row], make: impl Fn(&Row) -> Out) -> Vec<Out> {
    rows.iter().take(MAX_ROWS).map(make).collect()
}

fn tally((name, found): &(String, Tally)) -> PerfTally {
    PerfTally {
        name: name.clone(),
        count: Figure::from(found.count),
        ms: Figure::from(found.ms),
        mean_ms: Figure::from(mean_of(found)),
    }
}

fn tallies(table: &str, ranked: &[(String, Tally)]) -> Vec<PerfTally> {
    all(&default_order(table, &TALLY_COLUMNS, ranked), tally)
}

fn tokens(found: &Tokens) -> PerfTokens {
    PerfTokens {
        input: Figure::from(found.input),
        output: Figure::from(found.output),
        cache_create: Figure::from(found.cache_create),
        cache_read: Figure::from(found.cache_read),
        thinking: Figure::from(found.thinking),
        calls: Figure::from(found.calls),
        turns: Figure::from(found.turns),
        peak_context: Figure::from(found.peak_context),
        mean_context: Figure::from(mean_context(found)),
        sidechain_calls: Figure::from(found.sidechain_calls),
        hit_pct: opt(hit_pct(found)),
    }
}

fn cost(found: &Cost) -> PerfCost {
    PerfCost {
        usd: Figure::from(found.usd),
        priced: Figure::from(found.priced),
        unpriced: Figure::from(found.unpriced),
        usd_per_turn: opt(usd_per_turn(found)),
    }
}

fn compaction(found: &Compaction) -> PerfCompaction {
    let (before, after) = compaction_means(found);

    PerfCompaction {
        count: Figure::from(found.count),
        auto: Figure::from(found.auto),
        manual: Figure::from(found.manual),
        mean_before: opt(before),
        mean_after: opt(after),
        turns_between: opt(turns_between(found)),
    }
}

fn subagents(found: &Subagents) -> PerfSubagents {
    PerfSubagents {
        count: Figure::from(found.count),
        ms: Figure::from(found.ms),
        measured: Figure::from(found.measured),
        tokens: Figure::from(subagent_tokens(found)),
        cache_tokens: Some(Figure::from(cache_tokens(&found.tokens))),
        cost: cost(&found.cost),
    }
}

fn human(found: &HumanStats) -> PerfHuman {
    PerfHuman {
        prompts: found.prompts,
        auto: found.auto,
        measured: found.measured,
        chars: found.chars,
        mean_chars: opt(mean_chars(found)),
        max_chars: found.max_chars,
        buckets: found.buckets.to_vec(),
        questions_asked: found.questions_asked,
        questions_answered: found.questions_answered,
        questions_declined: found.questions_declined,
        permissions_asked: found.permissions_asked,
        permissions_answered: found.permissions_answered,
        permissions_declined: found.permissions_declined,
    }
}

fn summary(found: &Summary) -> PerfSummary {
    let checks = check_total(found);

    PerfSummary {
        sessions: Figure::from(found.sessions),
        turns: Figure::from(found.turns),
        turn_ms: Figure::from(found.turn_ms),
        active_ms: Figure::from(active_ms(found)),
        model_ms: Figure::from(found.model_ms),
        tool_ms: Figure::from(found.tool_ms),
        permission_ms: Figure::from(found.permission_ms),
        permissions: Figure::from(found.permissions),
        question_ms: Figure::from(found.question_ms),
        questions: Figure::from(found.questions),
        blocked_ms: Figure::from(found.blocked_ms),
        idle_ms: Figure::from(found.idle_ms),
        away_ms: Figure::from(found.away_ms),
        tool_calls: Figure::from(found.tool_calls),
        max_calls_per_turn: Figure::from(found.max_calls_per_turn),
        check_runs: Figure::from(checks.count),
        check_ms: Figure::from(checks.ms),
        tokens: tokens(&found.tokens),
        cost: cost(&found.cost),
        compaction: found.compaction.as_ref().map(compaction),
        subagents: found.subagents.as_ref().map(subagents),
        human: found.human.as_ref().map(human),
        tools: tallies("tools", &by_ms(&found.tools)),
        bash: tallies("bash", &by_ms(&found.bash)),
        checks: all(
            &default_order("checks", &CHECK_COLUMNS, &by_group_ms(found)),
            |(name, group)| PerfCheckGroup {
                name: name.clone(),
                count: Figure::from(group.count),
                ms: Figure::from(group.ms),
                mean_ms: Figure::from(mean_of(&Tally {
                    count: group.count,
                    ms: group.ms,
                })),
                failed: Figure::from(group.failed),
                queued_ms: Figure::from(group.queued_ms),
            },
        ),
        skills: all(
            &default_order("skills", &SKILL_COLUMNS, &by_runs(found)),
            tally,
        ),
        skill_tokens: all(
            &default_order("skill tokens", &SKILL_TOKEN_COLUMNS, &by_tokens(found)),
            |(name, spent)| PerfSkill {
                name: name.clone(),
                turns: Figure::from(spent.turns),
                tokens: Figure::from(spent.tokens),
                cache_tokens: opt(spent.cache_tokens),
                usd: (spent.priced > 0.0).then(|| Figure::from(spent.usd)),
            },
        ),
    }
}

pub(crate) fn stage(found: &StageTally) -> PerfStage {
    PerfStage {
        stage: found.stage.clone(),
        entries: Figure::from(found.entries),
        reentries: Figure::from(found.reentries),
        wall_ms: Figure::from(found.wall_ms),
        turns: Figure::from(found.turns),
        turn_ms: Figure::from(found.turn_ms),
        input_tokens: Figure::from(found.input_tokens),
        output_tokens: Figure::from(found.output_tokens),
        cache_read_tokens: opt(found.cache_read_tokens),
        cache_create_tokens: opt(found.cache_create_tokens),
        subagent_tokens: Figure::from(found.subagent_tokens),
        subagent_cache_tokens: opt(found.subagent_cache_tokens),
        cost_usd: Figure::from(found.cost_usd),
        subagent_cost_usd: Figure::from(found.subagent_cost_usd),
        checks: Figure::from(found.checks),
        check_failures: Figure::from(found.check_failures),
        external_wait_ms: Figure::from(found.external_wait_ms),
    }
}

fn stages(rows: &[StageTally]) -> Vec<PerfStage> {
    all(&default_order("stages", &STAGE_COLUMNS, rows), stage)
}

fn reclaim(found: &ReclaimRow) -> PerfReclaim {
    PerfReclaim {
        ws: found.ws.clone(),
        count: Figure::from(found.count),
        cpu: Figure::from(found.cpu),
        memory: Figure::from(found.memory),
        slept: Figure::from(found.slept),
        reniced: Figure::from(found.reniced),
        slept_ms: Figure::from(found.slept_ms),
        last_at: Figure::from(found.last_at),
        last: found.last.clone(),
    }
}

fn pr(found: &PrRow) -> PerfPr {
    PerfPr {
        ws: found.ws.clone(),
        repo: found.repo.clone(),
        number: Figure::from(found.number),
        state: found.state.clone(),
        turns: Figure::from(found.turns),
        cost_usd: opt(found.cost_usd),
        unpriced_turns: Figure::from(found.unpriced_turns),
        check_runs: Figure::from(found.check_runs),
        check_reruns: Figure::from(found.check_reruns),
        loops: opt(found.loops),
        commits_after_open: opt(found.commits_after_open),
        open_to_green_ms: opt(found.open_to_green_ms),
        green_to_merge_ms: opt(found.green_to_merge_ms),
        open_to_merge_ms: opt(found.open_to_merge_ms),
        review_wait_ms: opt(found.review_wait_ms),
        review_resolve_ms: opt(found.review_resolve_ms),
    }
}

fn cycle(found: &CycleRow) -> PerfCycle {
    PerfCycle {
        ws: found.ws.clone(),
        items: found.items.clone(),
        to_first_commit_ms: opt(found.to_first_commit_ms),
        to_pr_ms: opt(found.to_pr_ms),
        to_merge_ms: opt(found.to_merge_ms),
        total_ms: opt(found.total_ms),
    }
}

fn waits(found: &WaitsMs) -> PerfWaits {
    PerfWaits {
        queue: Figure::from(found.queue),
        head_of_line: Figure::from(found.head_of_line),
        parallel: Figure::from(found.parallel),
        heavy: Figure::from(found.heavy),
        load: Figure::from(found.load),
        cpu: Figure::from(found.cpu),
        memory: (found.memory > 0.0).then(|| Figure::from(found.memory)),
        overhead: Figure::from(found.overhead),
        detached: Figure::from(found.detached),
    }
}

fn pressure(found: &CheckPressure) -> PerfPressure {
    PerfPressure {
        max_parallel: opt(found.max_parallel),
        runs: Figure::from(found.runs),
        waited: Figure::from(found.waited),
        queued_ms: Figure::from(found.queued_ms),
        max_depth: Figure::from(found.max_depth),
        cap_ms: Figure::from(found.cap_ms),
        gate_ms: Figure::from(found.gate_ms),
        waits_ms: waits(&found.waits_ms),
        unattributed_ms: Figure::from(found.unattributed_ms),
        untracked_ms: Figure::from(found.untracked_ms),
        hours: all(&found.hours, |hour| PerfHour {
            hour: Figure::from(hour.hour),
            runs: Figure::from(hour.runs),
            waited: Figure::from(hour.waited),
            queued_ms: Figure::from(hour.queued_ms),
            depth_sum: Figure::from(hour.depth_sum),
            max_depth: Figure::from(hour.max_depth),
            cap_ms: Figure::from(hour.cap_ms),
            gate_ms: Figure::from(hour.gate_ms),
            waits_ms: waits(&hour.waits_ms),
        }),
    }
}

fn command(found: &CommandRow) -> PerfCommand {
    let row = PerfCommand {
        source: found.source.clone(),
        label: found.label.clone(),
        kind: found.cls.clone(),
        count: found.count,
        ms: found.ms,
        mean_ms: found.ms.checked_div(found.count),
        max_ms: found.max_ms,
        failed: found.failed,
        queued_ms: found.queued_ms,
        fulls: found.fulls.clone(),
        mean_context: mean_ctx(found),
        marks: PerfMarks::default(),
    };

    PerfCommand {
        marks: marks::command(&row),
        ..row
    }
}

fn call(found: &CallRow) -> PerfCall {
    let row = PerfCall {
        id: found.id.clone(),
        ws: found.ws.clone(),
        tool: found.tool.clone(),
        label: found.label.clone(),
        at: found.at,
        ms: found.ms,
        chars: found.chars,
        failed: found.failed,
        slow: found.slow,
        retried: found.retried,
        large: found.large,
        marks: PerfMarks::default(),
    };

    PerfCall {
        marks: marks::call(&row),
        ..row
    }
}

fn idle(found: &IdleWorkspace) -> PerfIdle {
    PerfIdle {
        ws: found.ws.clone(),
        idle_days: Figure::from(found.idle_days),
        last_turn_at: opt(found.last_turn_at),
    }
}

/// A workspace with nothing to show in the window.
fn is_idle(row: &WorkspaceSummary) -> bool {
    let found = &row.summary;

    found.turns == 0.0
        && found.turn_ms == 0.0
        && found.tool_calls == 0.0
        && found.blocked_ms == 0.0
        && found.tools.is_empty()
        && found.checks.is_empty()
        && row.stages.is_empty()
}

fn active(data: &Window) -> impl Iterator<Item = &WorkspaceSummary> {
    data.workspaces.iter().filter(|row| !is_idle(row))
}

fn dashboard(views: &Views, data: &Window) -> PerfDashboard {
    let slowest = by_worst_run(&data.commands);

    PerfDashboard {
        summary: summary(&data.dashboard),
        stages: stages(&data.stages),
        workspace_count: Figure::from(active(data).count().to_f64().unwrap_or_default()),
        reclaims: capped(
            &default_order("reclaims", &RECLAIM_COLUMNS, &data.reclaims),
            reclaim,
        ),
        prs: capped(&default_order("prs", &PR_COLUMNS, &data.prs), pr),
        cycles: capped(
            &default_order("cycles", &CYCLE_COLUMNS, &data.cycles),
            cycle,
        ),
        pressure: pressure(&data.pressure),
        idle: capped(&default_order("idle", &IDLE_COLUMNS, &views.idle), idle),
        idle_days: Figure::from(views.idle_days.unwrap_or(IDLE_DAYS)),
        slowest: capped(
            &default_order("commands", &COMMAND_COLUMNS, &slowest),
            command,
        ),
    }
}

fn workspace(found: &WorkspaceSummary) -> PerfWorkspace {
    let row = PerfWorkspace {
        ws: found.ws.clone(),
        summary: summary(&found.summary),
        stages: stages(&found.stages),
        marks: PerfMarks::default(),
    };

    PerfWorkspace {
        marks: marks::workspace(&row),
        ..row
    }
}

fn repo(found: &RepoSummary) -> PerfRepo {
    PerfRepo {
        repo: found.repo.clone(),
        count: Figure::from(found.count),
        ms: Figure::from(found.ms),
        queued_ms: Figure::from(found.queued_ms),
        failed: Figure::from(found.failed),
        groups: top_groups(found)
            .into_iter()
            .map(|(name, group)| PerfRepoGroup {
                name: name.clone(),
                count: Figure::from(group.count),
                ms: Figure::from(group.ms),
                failed: Figure::from(group.failed),
                queued_ms: Figure::from(group.queued_ms),
                fulls: group.fulls.clone(),
            })
            .collect(),
    }
}

fn denial(found: &DenialRow) -> PerfDenial {
    let row = PerfDenial {
        source: found.source.clone(),
        rule: found.rule.clone(),
        reason: found.reason.clone(),
        count: found.count,
        workspaces: found.workspaces.clone(),
        tools: found.tools.clone(),
        command_classes: found.command_classes.clone(),
        first_at: found.first_at,
        last_at: found.last_at,
        marks: PerfMarks::default(),
    };

    PerfDenial {
        marks: marks::denial(&row),
        ..row
    }
}

fn stat(found: Stat) -> PerfStat {
    PerfStat {
        avg: Figure::from(found.avg),
        p95: Figure::from(found.p95),
        max: Figure::from(found.max),
    }
}

fn usage(found: &UsageRow, now: i64) -> PerfUsage {
    let row = PerfUsage {
        ws: found.ws.clone(),
        samples: found.samples,
        covered_ms: found.covered_ms,
        mem_kb: stat(found.mem_kb),
        cpu: stat(found.cpu),
        procs_max: found.procs_max,
        last_at: found.last_at,
        last_mem_kb: Figure::from(found.last_mem_kb),
        last_cpu: Figure::from(found.last_cpu),
        last_procs: found.last_procs,
        gpu: found.gpu.map(stat),
        last_gpu: found.last_gpu.map(Figure::from),
        marks: PerfMarks::default(),
    };

    PerfUsage {
        marks: marks::usage(&row, now),
        ..row
    }
}

fn limit(found: LimitStats) -> PerfLimit {
    PerfLimit {
        pct: stat(found.pct),
        last_pct: Figure::from(found.last.pct),
        burn_per_hour: opt(found.burn_per_hour),
        resets_at: opt(found.last.resets_at),
        projected_pct: opt(found.projected_pct),
    }
}

fn limits(found: LimitsView) -> PerfLimits {
    PerfLimits {
        five_hour: found.five_hour.map(limit),
        weekly: found.weekly.map(limit),
    }
}

fn series(values: &[Option<f64>]) -> Vec<Option<Figure>> {
    all(values, |value| opt(*value))
}

fn machine(found: &MachineView) -> PerfMachine {
    let stats = found.stats;

    PerfMachine {
        samples: stats.samples,
        covered_ms: Figure::from(stats.covered_ms),
        pressure_ms: Figure::from(stats.pressure_ms),
        cpu_stat: stats.cpu.map(stat),
        load_stat: stats.load1.map(stat),
        mem_used_pct: stat(stats.mem_used_percent),
        swap_used_pct: stat(stats.swap_used_percent),
        mem_avail_min_kb: Figure::from(stats.mem_avail_min_kb),
        mem_total_kb: Figure::from(stats.last.mem_total_kb),
        last_at: stats.last.at,
        last_cpu: stats.last.cpu.map(Figure::from),
        last_load: stats.last.load1.map(Figure::from),
        last_mem_pct: stats.last.mem_used_percent.map(Figure::from),
        last_stall: stats.last.psi_memory.map(Figure::from),
        cpu: series(&found.cpu),
        mem: series(&found.mem),
        load: series(&found.load),
        stall: series(&found.stall),
        gpu_stat: stats.gpu.map(stat),
        last_gpu: stats.last.gpu.map(Figure::from),
        gpu: series(&found.gpu),
        from: opt(found.from),
        to: opt(found.to),
        thresholds: Vec::new(),
    }
}

fn error(found: &ErrorRow, now: i64) -> PerfError {
    let row = PerfError {
        component: found.component.clone(),
        message: found.message.clone(),
        count: found.count,
        first_at: found.first_at,
        last_at: found.last_at,
        workspaces: found.workspaces.clone(),
        stack: found.stack.clone(),
        frame: found.frame.clone(),
        build: found.build.clone(),
        fatal: found.fatal,
        op: found.op.as_ref().map(|op| PerfErrorOp {
            cmd: op.cmd.clone(),
            argv: op.argv.clone(),
            exit: op.exit,
            timeout: op.timeout,
        }),
        marks: PerfMarks::default(),
    };

    PerfError {
        marks: marks::error(&row, now),
        ..row
    }
}

/// A window `perf.json` does not hold has no rows.
#[must_use]
pub fn perf(input: Input) -> Perf {
    Perf {
        controls: input.controls,
        picks: input.picks,
        cost_totals: input.cost_totals,
        ..perf_of(
            &input.window,
            &input.views,
            input.problem,
            &input.thresholds,
        )
    }
}

#[must_use]
pub fn perf_of(
    window: &str,
    views: &Views,
    problem: Option<String>,
    thresholds: &[PerfThreshold],
) -> Perf {
    let empty = Window::default();
    let data = views.windows.get(window).unwrap_or(&empty);

    let now = views.at.and_then(|at| at.to_i64()).unwrap_or_default();

    Perf {
        at: opt(views.at),
        problem,
        dashboard: dashboard(views, data),
        cost_totals: None,
        workspaces: capped(
            &list_sessions(
                &active(data).cloned().collect::<Vec<_>>(),
                Some(WORKSPACE_DEFAULT),
            ),
            workspace,
        ),
        repos: capped(&list_repos(&data.repos, Some(REPO_DEFAULT)), repo),
        commands: capped(
            &list_commands(&data.commands, CommandSource::All, None),
            command,
        ),
        denials: capped(&list_denials(&data.denials, None), denial),
        usage: capped(&list_usage(&data.usage, None), |found| usage(found, now)),
        limits: data.limits.map(limits),
        machine: data.machine.as_ref().map(|found| PerfMachine {
            thresholds: thresholds.to_vec(),
            ..machine(found)
        }),
        spawns: data.spawns.clone(),
        trends: data.trends.clone(),
        errors: capped(&list_errors(&data.errors, None), |found| error(found, now)),
        calls: data.calls.iter().map(call).collect(),
        controls: None,
        controls_at: None,
        picks: None,
        overbridge: None,
        window: window.to_owned(),
    }
}

const fn kind(found: GroupKind) -> ProcKind {
    match found {
        GroupKind::Workspace => ProcKind::Workspace,
        GroupKind::Orchestration => ProcKind::Orchestration,
        GroupKind::Session => ProcKind::Session,
        GroupKind::Server => ProcKind::Server,
        GroupKind::Stray => ProcKind::Stray,
        GroupKind::Gone => ProcKind::Gone,
    }
}

fn process(found: &ProcNode) -> PerfProc {
    PerfProc {
        pid: found.pid,
        comm: found.comm.clone(),
        label: found.label.clone(),
        cpu_pct: Figure::from(found.cpu_percent),
        rss_kb: Figure::from(found.rss_kb),
        elapsed_seconds: Figure::from(found.elapsed_seconds),
        gpu_pct: found.gpu_percent.map(Figure::from),
        children: by_cpu(&found.children).into_iter().map(process).collect(),
    }
}

fn group(found: &UsageGroup) -> PerfProcGroup {
    PerfProcGroup {
        name: found.name.clone(),
        kind: kind(found.kind),
        urgent: found.kind.urgent(),
        note: note(found.kind).map(str::to_owned),
        procs: found.procs,
        cpu_pct: Figure::from(found.cpu_percent),
        rss_kb: Figure::from(found.rss_kb),
        gpu_pct: found.gpu_percent.map(Figure::from),
        roots: all(&found.roots, process),
        subagents: all(&found.subagents, |agent| PerfSubagent {
            id: agent.id.clone(),
            kind: agent.kind.clone(),
        }),
        series: Vec::new(),
    }
}

/// Strays and gone workspaces come first, then the busiest groups.
#[must_use]
pub fn procs(input: ProcsInput) -> Procs {
    procs_of(input.snapshot.as_ref(), input.problem)
}

#[must_use]
pub fn procs_of(snapshot: Option<&UsageSnapshot>, problem: Option<String>) -> Procs {
    Procs {
        at: snapshot.map(|found| found.at),
        problem,
        groups: snapshot.map_or_else(Vec::new, |found| {
            all(&sort_groups(&found.groups, Some(PROC_DEFAULT)), group)
        }),
    }
}
