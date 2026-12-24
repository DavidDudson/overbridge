//! The Perf views as the GUI's models. Rows are ordered by the functions the pane draws with, so both show the same.

use ob_history::num::num;
use ob_proto::gui::perf::{
    Perf, PerfCheckGroup, PerfCommand, PerfCompaction, PerfCost, PerfCycle, PerfDashboard,
    PerfDenial, PerfError, PerfErrorOp, PerfHour, PerfHuman, PerfIdle, PerfLimit, PerfLimits,
    PerfMachine, PerfPr, PerfPressure, PerfProc, PerfProcGroup, PerfReclaim, PerfRepo,
    PerfRepoGroup, PerfSkill, PerfStage, PerfStat, PerfSubagent, PerfSubagents, PerfSummary,
    PerfTally, PerfTokens, PerfUsage, PerfWaits, PerfWorkspace, ProcKind, Procs,
};
use serde::Deserialize;
use serde_json::{Number, Value};

use crate::commands::{COMMAND_COLUMNS, mean_ctx};
use crate::dash_builder::default_order;
use crate::dash_rows::{CYCLE_COLUMNS, IDLE_COLUMNS, PR_COLUMNS, RECLAIM_COLUMNS, STAGE_COLUMNS};
use crate::dash_sections::by_worst_run;
use crate::dashboard::{
    CHECK_COLUMNS, SKILL_COLUMNS, SKILL_TOKEN_COLUMNS, TALLY_COLUMNS, active_ms, by_group_ms,
    by_ms, by_runs, by_tokens, check_total, compaction_means, hit_pct, mean_context, mean_of,
    subagent_tokens, turns_between, usd_per_turn,
};
use crate::human::mean_chars;
use crate::procs::{by_cpu, note, sort_groups};
use crate::sessions::top_groups;
use crate::{
    CheckPressure, CommandRow, CommandSource, Compaction, Cost, CycleRow, DenialRow, ErrorRow,
    GroupKind, HumanStats, IdleWorkspace, LimitStats, LimitsView, MachineView, PROC_DEFAULT, PrRow,
    ProcNode, REPO_DEFAULT, ReclaimRow, RepoSummary, StageTally, Stat, Subagents, Summary, Tally,
    Tokens, UsageGroup, UsageRow, UsageSnapshot, Views, WORKSPACE_DEFAULT, WaitsMs, Window,
    WorkspaceSummary, list_commands, list_denials, list_errors, list_repos, list_sessions,
    list_usage,
};

/// The days a claim is idle for when `perf.json` names none.
const IDLE_DAYS: f64 = 7.0;

/// What [`perf`] is built from.
#[derive(Debug, Default, Deserialize)]
pub struct Input {
    pub window: String,
    #[serde(default)]
    pub views: Views,
    #[serde(default)]
    pub problem: Option<String>,
}

/// What [`procs`] is built from.
#[derive(Debug, Default, Deserialize)]
pub struct ProcsInput {
    #[serde(default)]
    pub snapshot: Option<UsageSnapshot>,
    #[serde(default)]
    pub problem: Option<String>,
}

fn number(value: f64) -> Number {
    match num(value) {
        Value::Number(found) => found,
        Value::Null | Value::Bool(_) | Value::String(_) | Value::Array(_) | Value::Object(_) => {
            Number::from(0)
        }
    }
}

fn opt(value: Option<f64>) -> Option<Number> {
    value.map(number)
}

fn all<Row, Out>(rows: &[Row], make: impl Fn(&Row) -> Out) -> Vec<Out> {
    rows.iter().map(make).collect()
}

fn tally((name, found): &(String, Tally)) -> PerfTally {
    PerfTally {
        name: name.clone(),
        count: number(found.count),
        ms: number(found.ms),
        mean_ms: number(mean_of(found)),
    }
}

fn tallies(table: &str, ranked: &[(String, Tally)]) -> Vec<PerfTally> {
    all(&default_order(table, &TALLY_COLUMNS, ranked), tally)
}

fn tokens(found: &Tokens) -> PerfTokens {
    PerfTokens {
        input: number(found.input),
        output: number(found.output),
        cache_create: number(found.cache_create),
        cache_read: number(found.cache_read),
        thinking: number(found.thinking),
        calls: number(found.calls),
        turns: number(found.turns),
        peak_context: number(found.peak_context),
        mean_context: number(mean_context(found)),
        sidechain_calls: number(found.sidechain_calls),
        hit_pct: opt(hit_pct(found)),
    }
}

fn cost(found: &Cost) -> PerfCost {
    PerfCost {
        usd: number(found.usd),
        priced: number(found.priced),
        unpriced: number(found.unpriced),
        usd_per_turn: opt(usd_per_turn(found)),
    }
}

fn compaction(found: &Compaction) -> PerfCompaction {
    let (before, after) = compaction_means(found);

    PerfCompaction {
        count: number(found.count),
        auto: number(found.auto),
        manual: number(found.manual),
        mean_before: opt(before),
        mean_after: opt(after),
        turns_between: opt(turns_between(found)),
    }
}

fn subagents(found: &Subagents) -> PerfSubagents {
    PerfSubagents {
        count: number(found.count),
        ms: number(found.ms),
        measured: number(found.measured),
        tokens: number(subagent_tokens(found)),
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
        sessions: number(found.sessions),
        turns: number(found.turns),
        turn_ms: number(found.turn_ms),
        active_ms: number(active_ms(found)),
        model_ms: number(found.model_ms),
        tool_ms: number(found.tool_ms),
        permission_ms: number(found.permission_ms),
        permissions: number(found.permissions),
        question_ms: number(found.question_ms),
        questions: number(found.questions),
        blocked_ms: number(found.blocked_ms),
        idle_ms: number(found.idle_ms),
        away_ms: number(found.away_ms),
        tool_calls: number(found.tool_calls),
        max_calls_per_turn: number(found.max_calls_per_turn),
        check_runs: number(checks.count),
        check_ms: number(checks.ms),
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
                count: number(group.count),
                ms: number(group.ms),
                mean_ms: number(mean_of(&Tally {
                    count: group.count,
                    ms: group.ms,
                })),
                failed: number(group.failed),
                queued_ms: number(group.queued_ms),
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
                turns: number(spent.turns),
                tokens: number(spent.tokens),
                usd: (spent.priced > 0.0).then(|| number(spent.usd)),
            },
        ),
    }
}

fn stage(found: &StageTally) -> PerfStage {
    PerfStage {
        stage: found.stage.clone(),
        entries: number(found.entries),
        reentries: number(found.reentries),
        wall_ms: number(found.wall_ms),
        turns: number(found.turns),
        turn_ms: number(found.turn_ms),
        input_tokens: number(found.input_tokens),
        output_tokens: number(found.output_tokens),
        subagent_tokens: number(found.subagent_tokens),
        cost_usd: number(found.cost_usd),
        subagent_cost_usd: number(found.subagent_cost_usd),
        checks: number(found.checks),
        check_failures: number(found.check_failures),
        external_wait_ms: number(found.external_wait_ms),
    }
}

fn stages(rows: &[StageTally]) -> Vec<PerfStage> {
    all(&default_order("stages", &STAGE_COLUMNS, rows), stage)
}

fn reclaim(found: &ReclaimRow) -> PerfReclaim {
    PerfReclaim {
        ws: found.ws.clone(),
        count: number(found.count),
        cpu: number(found.cpu),
        memory: number(found.memory),
        slept: number(found.slept),
        reniced: number(found.reniced),
        slept_ms: number(found.slept_ms),
        last_at: number(found.last_at),
        last: found.last.clone(),
    }
}

fn pr(found: &PrRow) -> PerfPr {
    PerfPr {
        ws: found.ws.clone(),
        repo: found.repo.clone(),
        number: number(found.number),
        state: found.state.clone(),
        turns: number(found.turns),
        cost_usd: opt(found.cost_usd),
        unpriced_turns: number(found.unpriced_turns),
        check_reruns: number(found.check_reruns),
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
        queue: number(found.queue),
        head_of_line: number(found.head_of_line),
        parallel: number(found.parallel),
        heavy: number(found.heavy),
        load: number(found.load),
        cpu: number(found.cpu),
        overhead: number(found.overhead),
        detached: number(found.detached),
    }
}

fn pressure(found: &CheckPressure) -> PerfPressure {
    PerfPressure {
        max_parallel: opt(found.max_parallel),
        runs: number(found.runs),
        waited: number(found.waited),
        queued_ms: number(found.queued_ms),
        max_depth: number(found.max_depth),
        cap_ms: number(found.cap_ms),
        gate_ms: number(found.gate_ms),
        waits_ms: waits(&found.waits_ms),
        unattributed_ms: number(found.unattributed_ms),
        untracked_ms: number(found.untracked_ms),
        hours: all(&found.hours, |hour| PerfHour {
            hour: number(hour.hour),
            runs: number(hour.runs),
            waited: number(hour.waited),
            queued_ms: number(hour.queued_ms),
            depth_sum: number(hour.depth_sum),
            max_depth: number(hour.max_depth),
            cap_ms: number(hour.cap_ms),
            gate_ms: number(hour.gate_ms),
            waits_ms: waits(&hour.waits_ms),
        }),
    }
}

fn command(found: &CommandRow) -> PerfCommand {
    PerfCommand {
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
    }
}

fn idle(found: &IdleWorkspace) -> PerfIdle {
    PerfIdle {
        ws: found.ws.clone(),
        idle_days: number(found.idle_days),
        last_turn_at: opt(found.last_turn_at),
    }
}

fn dashboard(views: &Views, data: &Window) -> PerfDashboard {
    let slowest = by_worst_run(&data.commands);

    PerfDashboard {
        summary: summary(&data.dashboard),
        stages: stages(&data.stages),
        reclaims: all(
            &default_order("reclaims", &RECLAIM_COLUMNS, &data.reclaims),
            reclaim,
        ),
        prs: all(&default_order("prs", &PR_COLUMNS, &data.prs), pr),
        cycles: all(
            &default_order("cycles", &CYCLE_COLUMNS, &data.cycles),
            cycle,
        ),
        pressure: pressure(&data.pressure),
        idle: all(&default_order("idle", &IDLE_COLUMNS, &views.idle), idle),
        idle_days: number(views.idle_days.unwrap_or(IDLE_DAYS)),
        slowest: all(
            &default_order("commands", &COMMAND_COLUMNS, &slowest),
            command,
        ),
    }
}

fn workspace(found: &WorkspaceSummary) -> PerfWorkspace {
    PerfWorkspace {
        ws: found.ws.clone(),
        summary: summary(&found.summary),
        stages: stages(&found.stages),
    }
}

fn repo(found: &RepoSummary) -> PerfRepo {
    PerfRepo {
        repo: found.repo.clone(),
        count: number(found.count),
        ms: number(found.ms),
        queued_ms: number(found.queued_ms),
        failed: number(found.failed),
        groups: top_groups(found)
            .into_iter()
            .map(|(name, group)| PerfRepoGroup {
                name: name.clone(),
                count: number(group.count),
                ms: number(group.ms),
                failed: number(group.failed),
                queued_ms: number(group.queued_ms),
                fulls: group.fulls.clone(),
            })
            .collect(),
    }
}

fn denial(found: &DenialRow) -> PerfDenial {
    PerfDenial {
        source: found.source.clone(),
        rule: found.rule.clone(),
        reason: found.reason.clone(),
        count: found.count,
        workspaces: found.workspaces.clone(),
        tools: found.tools.clone(),
        command_classes: found.command_classes.clone(),
        first_at: found.first_at,
        last_at: found.last_at,
    }
}

fn stat(found: Stat) -> PerfStat {
    PerfStat {
        avg: number(found.avg),
        p95: number(found.p95),
        max: number(found.max),
    }
}

fn usage(found: &UsageRow) -> PerfUsage {
    PerfUsage {
        ws: found.ws.clone(),
        samples: found.samples,
        covered_ms: found.covered_ms,
        mem_kb: stat(found.mem_kb),
        cpu: stat(found.cpu),
        procs_max: found.procs_max,
        last_at: found.last_at,
        last_mem_kb: number(found.last_mem_kb),
        last_cpu: number(found.last_cpu),
        last_procs: found.last_procs,
    }
}

fn limit(found: LimitStats) -> PerfLimit {
    PerfLimit {
        pct: stat(found.pct),
        last_pct: number(found.last.pct),
        burn_per_hour: opt(found.burn_per_hour),
    }
}

fn limits(found: LimitsView) -> PerfLimits {
    PerfLimits {
        five_hour: found.five_hour.map(limit),
        weekly: found.weekly.map(limit),
    }
}

fn series(values: &[Option<f64>]) -> Vec<Option<Number>> {
    all(values, |value| opt(*value))
}

fn machine(found: &MachineView) -> PerfMachine {
    let stats = found.stats;

    PerfMachine {
        samples: stats.samples,
        covered_ms: number(stats.covered_ms),
        pressure_ms: number(stats.pressure_ms),
        cpu_stat: stats.cpu.map(stat),
        load_stat: stats.load1.map(stat),
        mem_used_pct: stat(stats.mem_used_percent),
        swap_used_pct: stat(stats.swap_used_percent),
        mem_avail_min_kb: number(stats.mem_avail_min_kb),
        mem_total_kb: number(stats.last.mem_total_kb),
        last_at: stats.last.at,
        cpu: series(&found.cpu),
        mem: series(&found.mem),
        load: series(&found.load),
        stall: series(&found.stall),
    }
}

fn error(found: &ErrorRow) -> PerfError {
    PerfError {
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
    }
}

/// One window of `perf.json`; a window it does not hold has no rows.
#[must_use]
pub fn perf(input: Input) -> Perf {
    perf_of(&input.window, &input.views, input.problem)
}

/// [`perf`] over views the caller keeps.
#[must_use]
pub fn perf_of(window: &str, views: &Views, problem: Option<String>) -> Perf {
    let empty = Window::default();
    let data = views.windows.get(window).unwrap_or(&empty);

    Perf {
        at: opt(views.at),
        problem,
        dashboard: dashboard(views, data),
        workspaces: all(
            &list_sessions(&data.workspaces, Some(WORKSPACE_DEFAULT)),
            workspace,
        ),
        repos: all(&list_repos(&data.repos, Some(REPO_DEFAULT)), repo),
        commands: all(
            &list_commands(&data.commands, CommandSource::All, None),
            command,
        ),
        denials: all(&list_denials(&data.denials, None), denial),
        usage: all(&list_usage(&data.usage, None), usage),
        limits: data.limits.map(limits),
        machine: data.machine.as_ref().map(machine),
        errors: all(&list_errors(&data.errors, None), error),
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
        cpu_pct: number(found.cpu_percent),
        rss_kb: number(found.rss_kb),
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
        cpu_pct: number(found.cpu_percent),
        rss_kb: number(found.rss_kb),
        roots: all(&found.roots, process),
        subagents: all(&found.subagents, |agent| PerfSubagent {
            id: agent.id.clone(),
            kind: agent.kind.clone(),
        }),
    }
}

/// The process sample, busiest group first after the strays and gone workspaces.
#[must_use]
pub fn procs(input: ProcsInput) -> Procs {
    procs_of(input.snapshot.as_ref(), input.problem)
}

/// [`procs`] over a sample the caller keeps.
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
