import { cacheHitRate } from "./usage";
import { checkPressure, type CheckPressure, runSpans } from "./check-pressure";
import { heavyWaitMs, WAIT_CAUSES, WaitCause, type WaitsMs } from "./wait-cause";
import { costLabel, formatUsd, type PriceTable } from "./prices";
import { mergeTallies, spanStats, STAGE_ORDER, stageLabel, type StageTally, stageTallies } from "./stage-stats";
import { type CycleRow, cycleRow, type PrRow, prRows } from "./pr-stats";
import type { WorkspaceLinks } from "./stats-links";
import { type ReclaimRow, reclaimRows } from "./reclaim-stats";
import { type DenialRow, denialRows } from "./denial";
import { humanLines } from "./human-stats";
import { type ErrorRow, errorRows } from "./engine-error-stats";
import type { WorkingHours } from "./working-hours";
import { emptySeries, gapMsFor, limitsView, type LimitsView, machineView, type MachineView, type Series, type UsageRow, usageRows } from "./usage-stats";
import { panelsOf } from "./review-enrich";
import { latestPanels, REVIEW_CACHE_PANELS, type WsReview } from "./review-metrics";
import { type CommandClass, type HistoryRecord, historyStore, mergeSummaries, type HistoryStore, type RepoSummary, type Summary, summarize, summarizeRepos } from "./history";

export { emptySummary, mergeSummaries } from "./history";

/** `1h05m`, `4m12s`, `3.4s`, `120ms`: the shortest honest form of a duration. */
export function duration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)}ms`;

  if (ms < 10_000) return `${(ms / 1000).toFixed(1)}s`;
  const s = Math.round(ms / 1000);

  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);

  if (m < 60) return `${m}m${String(s % 60).padStart(2, "0")}s`;

  return `${Math.floor(m / 60)}h${String(m % 60).padStart(2, "0")}m`;
}

/** One workspace's summary over a window. */
export interface WorkspaceSummary {
  ws: string;
  summary: Summary;
  /** Time, turns, tokens and checks per lifecycle stage, in lifecycle order. */
  stages?: StageTally[];
  /** The tool calls refused in the window, one row per case. */
  denials?: DenialRow[];
}

/** Summaries for `only` (default: every workspace with history), over the last `windowMs` (default: all time). */
export function summaries(store: HistoryStore = historyStore(), windowMs?: number, only?: string, now = Date.now(), prices?: PriceTable): WorkspaceSummary[] {
  const since = windowMs === undefined ? 0 : now - windowMs;

  return (only ? [only] : store.workspaces()).map((ws) => {
    const all = store.read(ws);

    return { ws, summary: summarize(all.filter((r) => r.at >= since), undefined, prices), stages: workspaceStages(all, now, since, prices), denials: denialRows([{ ws, records: all }], since) };
  });
}

/** Repos with the most check time first, then by name. */
export function rankedRepos(list: readonly RepoSummary[]): RepoSummary[] {
  return [...list].sort((a, b) => b.ms - a.ms || a.repo.localeCompare(b.repo));
}

/** Check runs per repo over the last `windowMs` (default: all time), from `only` (default: every workspace), busiest first. */
export function repoSummaries(store: HistoryStore = historyStore(), windowMs?: number, only?: string, now = Date.now()): RepoSummary[] {
  const since = windowMs === undefined ? 0 : now - windowMs;

  return rankedRepos(summarizeRepos((only ? [only] : store.workspaces()).flatMap((ws) => store.read(ws, since))));
}

/** Time the user could be watching: Claude's own, plus time blocked on the user and idle between turns. */
export const activeMs = (s: Summary) => s.modelMs + s.toolMs + s.blockedMs + s.idleMs;

/** Check runs across every class. */
export const checkTotals = (s: Summary) => Object.values(s.checks).reduce((n, c) => ({ count: n.count + (c?.count ?? 0), ms: n.ms + (c?.ms ?? 0) }), { count: 0, ms: 0 });

/** The share of `part` in `whole`, in percent to one decimal. */
export const percent = (part: number, whole: number) => (whole > 0 ? Math.round((part / whole) * 1000) / 10 : 0);

/** `12.4%`: `percent` as text. */
export const pct = (part: number, whole: number) => `${percent(part, whole).toFixed(1)}%`;

/** Check groups, slowest first. */
export const topGroups = (groups: Summary["groups"]) => Object.entries(groups).sort(([a, x], [b, y]) => y.ms - x.ms || a.localeCompare(b));

/** The windows the perf tab cycles through. */
export const WINDOWS: readonly { label: string; ms: number | undefined }[] = [
  { label: "1h", ms: 3600_000 },
  { label: "24h", ms: 24 * 3600_000 },
  { label: "7d", ms: 7 * 24 * 3600_000 },
  { label: "all", ms: undefined },
];

/** One kind of command, from Claude's Bash tool or from `overbridge check`. */
export interface CommandRow {
  source: "bash" | "check";
  /** `bun test` for Bash, the group (`check`) for a check run. */
  label: string;
  cls: CommandClass;
  count: number;
  ms: number;
  maxMs: number;
  failed: number;
  /** Check queue wait; always 0 for Bash. */
  queuedMs: number;
  /** Whole command lines, check runs only. */
  fulls: string[];
  /** Context the runs added, summed over the `ctxN` runs whose turn's transcript was read; Bash only. */
  ctx: number;
  ctxN: number;
}

/** Every command in the summary, Bash and check alike, slowest total first. */
export function commandRows(s: Summary): CommandRow[] {
  const bash = Object.entries(s.commands).map(([label, c]): CommandRow => ({ source: "bash", label, cls: c.cls, count: c.count, ms: c.ms, maxMs: c.maxMs, failed: c.failed, queuedMs: 0, fulls: [], ctx: c.ctx ?? 0, ctxN: c.ctxN ?? 0 }));
  const checks = Object.entries(s.groups).map(([label, g]): CommandRow => ({ source: "check", label, cls: g.cls, count: g.count, ms: g.ms, maxMs: g.maxMs ?? 0, failed: g.failed, queuedMs: g.queuedMs, fulls: g.fulls, ctx: 0, ctxN: 0 }));

  return [...bash, ...checks].sort((a, b) => b.ms - a.ms || a.label.localeCompare(b.label));
}

/** Every view of the history for one window. */
export interface WindowView {
  workspaces: WorkspaceSummary[];
  repos: RepoSummary[];
  /** Every workspace's summary added up. */
  dashboard: Summary;
  /** Every command, Bash and check, slowest first. */
  commands: CommandRow[];
  /** PRs of the workspaces in the window: cost, turns, reruns and lifecycle times. */
  prs: PrRow[];
  /** One cycle (created to merged) per workspace with a PR. */
  cycles: CycleRow[];
  /** Check queue pressure by hour. */
  pressure: CheckPressure;
  /** Every workspace's time, turns, tokens and checks per lifecycle stage. */
  stages: StageTally[];
  /** Workspaces whose build and test processes the reclaimer force-stopped. */
  reclaims: ReclaimRow[];
  /** Tool calls refused, one row per case (source and rule), most refused first. */
  denials: DenialRow[];
  /** The newest mob-review panels of the window, for the Mob review view's filters and drill-down. */
  reviews: WsReview[];
  /** Internal errors the engine reported over the window, one row per fingerprint (`src/engine-error-stats.ts`). */
  errors: ErrorRow[];
  /** Every workspace's memory and CPU over the window (`src/usage-series.ts`), the usage view's rows. */
  usage?: UsageRow[];
  /** The whole machine over the window, the machine view's summary and series; none before the first sample. */
  machine?: MachineView | undefined;
  /** Claude's usage limits over the window (session and weekly), folded; empty with no sample. */
  limits?: LimitsView | undefined;
}

/** What the views read besides history; each is injectable so tests need no state, config or `gh`. */
export interface ViewDeps {
  /** The root config's price table; none means no cost. */
  prices?: PriceTable | undefined;
  /** A workspace's links (PRs and items). */
  links?: ((ws: string) => WorkspaceLinks | undefined) | undefined;
  /** `check-queue.max-parallel`, for the cap/gate split of queue waits. */
  maxParallel?: number | undefined;
  hourOf?: ((ms: number) => number) | undefined;
  /** The usage series, read once for every window, and the longest gap a sample covers. */
  usage?: { series: () => Series; gapMs: number; workingHours?: WorkingHours | undefined } | undefined;
  /** The engine's error records (`<meta>/engine-errors`), read once for every window; none when unset. */
  errors?: (() => HistoryRecord[]) | undefined;
}

/** One workspace's stage tallies over the window from `since`. */
export const workspaceStages = (records: readonly HistoryRecord[], now: number, since: number, prices?: PriceTable): StageTally[] => stageTallies(spanStats(records, now, since, prices));

/** One line per stage: entries, wall time and its share, turns, tokens, cost, checks and the time spent waiting on others. */
export function stageTableLines(stages: readonly StageTally[]): string[] {
  const wall = stages.reduce((n, s) => n + s.wallMs, 0);

  return stages.map((s) => {
    const cost = s.costUsd + s.subagentCostUsd;
    const checks = s.checks ? `  ${s.checks} check${s.checks === 1 ? "" : "s"}${s.checkFailures ? ` (${s.checkFailures} failed)` : ""}` : "";

    return `${stageLabel(s.stage).padEnd(13)} ${`${s.entries}×`.padStart(4)}${s.reentries ? ` (+${s.reentries})` : "     "} ${duration(s.wallMs).padStart(7)} ${pct(s.wallMs, wall).padStart(5)}  ${String(s.turns).padStart(4)} turns ${duration(s.turnMs).padStart(7)}  ${formatTokens(s.inputTokens + s.outputTokens + s.subagentTokens).padStart(6)} tok${cost > 0 ? `  ${formatUsd(cost)}` : ""}${checks}  wait ${duration(s.externalWaitMs)}`;
  });
}

/** One line per case: source, rule, count, workspaces hit and when it was last seen (`ago` from `now`). */
export function denialTableLines(rows: readonly DenialRow[], now = Date.now()): string[] {
  return rows.map((r) => `${r.source.padEnd(10)} ${r.rule.slice(0, 56).padEnd(56)} ${`${r.count}×`.padStart(6)}  ${`${r.workspaces.length} ws`.padStart(6)}  last ${ago(now - r.lastAt)}`);
}

/** `5m`, `3h`, `2d`: how long ago, for a table. */
export function ago(ms: number): string {
  const m = Math.max(0, Math.floor(ms / 60_000));

  return m < 60 ? `${m}m` : m < 1440 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`;
}

/** All windows' views from one read of each workspace's history. Pure over `store`. */
export function computeViews(store: HistoryStore = historyStore(), now = Date.now(), deps: ViewDeps = {}): Record<string, WindowView> {
  const all = store.workspaces().map((ws) => ({ ws, records: store.read(ws) }));
  const series = deps.usage?.series() ?? emptySeries();
  const gapMs = deps.usage?.gapMs ?? gapMsFor(60);
  const engineErrors = deps.errors?.() ?? [];

  return Object.fromEntries(
    WINDOWS.map(({ label, ms }) => {
      const since = ms === undefined ? 0 : now - ms;
      const within = all.map(({ ws, records }) => ({ ws, records: records.filter((r) => r.at >= since) }));

      // a stage entered before the window still owns the time inside it, so stages read the whole history
      const workspaces = within.map(({ ws, records }, i) => ({ ws, summary: summarize(records, undefined, deps.prices), stages: workspaceStages(all[i]!.records, now, since, deps.prices) }));
      const dashboard = mergeSummaries(workspaces.map((w) => w.summary));
      const linked = within.map(({ ws, records }) => ({ ws, records, links: deps.links?.(ws) }));
      // a PR is in the window when the agent worked on it, or it opened or merged then
      const touched = (p: PrRow) => p.turns > 0 || p.checkReruns > 0 || [p.createdAt, p.mergedAt].some((t) => t !== undefined && Date.parse(t) >= since);
      const prs = linked.flatMap(({ ws, records, links }) => prRows(ws, records, links, deps.prices)).filter(touched);
      const cycles = linked.flatMap(({ links }) => cycleRow(links) ?? []).filter((c) => since === 0 || (c.mergedAt !== undefined && Date.parse(c.mergedAt) >= since));
      const pressure = checkPressure(within.flatMap((w) => runSpans(w.ws, w.records)), { maxParallel: deps.maxParallel, hourOf: deps.hourOf });

      const stages = mergeTallies(workspaces.map((w) => w.stages), STAGE_ORDER);
      const reclaims = reclaimRows(within);
      const denials = denialRows(within);

      const reviews = latestPanels(
        within.flatMap(({ ws }, i) => panelsOf(ws, all[i]!.records, deps.prices).filter((p) => p.record.at >= since)),
      )
        .toSorted((a, b) => b.record.at - a.record.at)
        .slice(0, REVIEW_CACHE_PANELS);

      return [label, { workspaces, repos: summarizeRepos(within.flatMap((w) => w.records)), dashboard, commands: commandRows(dashboard), prs, cycles, pressure, stages, reclaims, denials, errors: errorRows(engineErrors, since), reviews, usage: usageRows(series, since, now, gapMs), machine: machineView(series, since, now, gapMs), limits: limitsView(series, since, now, gapMs, deps.usage?.workingHours) }];
    }),
  );
}

/** Plain-text lines for one repo: its check time by group, with each group's share. */
export function repoLines(r: RepoSummary): string[] {
  const lines = [`${r.repo}: ${r.count} check run${r.count === 1 ? "" : "s"}, ${duration(r.ms)} running, ${duration(r.queuedMs)} queued${r.failed ? `, ${r.failed} failed` : ""}`];

  for (const [group, g] of topGroups(r.groups)) {
    lines.push(`  ${group.padEnd(14)} ${g.count}× ${duration(g.ms)} (${pct(g.ms, r.ms)})${g.failed ? ` ${g.failed} failed` : ""}  queued ${duration(g.queuedMs)}  ${g.fulls[0] ?? ""}`);
  }

  return lines;
}

/** `1.2M`, `34.5k`, `812`: a token count. */
export const formatTokens = (n: number): string => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e4 ? `${(n / 1e3).toFixed(1)}k` : String(Math.round(n)));

/** Plain-text token lines: input, output, cache and context sizes. */
export function tokenLines(s: Summary): string[] {
  const t = s.tokens;
  const hit = cacheHitRate(t);

  return [
    `  tokens   in ${formatTokens(t.input)}  out ${formatTokens(t.output)} (thinking ${formatTokens(t.thinking)})  cache write ${formatTokens(t.cacheCreate)}  cache read ${formatTokens(t.cacheRead)}  hit rate ${hit === undefined ? "n/a" : `${(hit * 100).toFixed(1)}%`}`,
    `  context  mean ${formatTokens(t.turns ? t.contextSum / t.turns : 0)} per turn, peak ${formatTokens(t.peakContext)}; ${t.calls} API call${t.calls === 1 ? "" : "s"} in ${t.turns} turn${t.turns === 1 ? "" : "s"}${t.sidechainCalls ? `, ${t.sidechainCalls} by subagents` : ""}`,
  ];
}

/** Plain-text lines for one workspace: the Claude split, then the check runs by class. */
export function summaryLines({ ws, summary: s, stages, denials }: WorkspaceSummary): string[] {
  const active = activeMs(s);
  const checkMs = checkTotals(s).ms;

  const lines = [
    `${ws}: ${s.turns} turn${s.turns === 1 ? "" : "s"}, ${duration(s.turnMs)} in turns`,
    `  claude   model ${duration(s.modelMs)} (${pct(s.modelMs, active)})  tools ${duration(s.toolMs)} (${pct(s.toolMs, active)})  ` +
      `blocked ${duration(s.blockedMs)} (${pct(s.blockedMs, active)}: permission ${duration(s.permissionMs)} ${s.permissions}×, questions ${duration(s.questionMs)} ${s.questions}×)  ` +
      `idle ${duration(s.idleMs)} (${pct(s.idleMs, active)})` +
      (s.awayMs > 0 ? `  away ${duration(s.awayMs)}` : ""),
    `  turns    ${s.toolCalls} tool call${s.toolCalls === 1 ? "" : "s"}, ${s.turns ? (s.toolCalls / s.turns).toFixed(1) : "0"} per turn, most ${s.maxCallsPerTurn}${s.toolFailures ? `, ${s.toolFailures} failed` : ""}${s.interrupted ? `, ${s.interrupted} interrupted turn${s.interrupted === 1 ? "" : "s"}` : ""}`,
  ];

  for (const l of humanLines(s.human)) lines.push(`  ${l}`);

  if (s.tokens.calls) lines.push(...tokenLines(s));
  lines.push(...extraLines(s));

  const tools = Object.entries(s.tools).sort(([, a], [, b]) => b.ms - a.ms);

  if (tools.length) lines.push(`  tools    ${tools.slice(0, 5).map(([t, v]) => `${t} ${v.count}× ${duration(v.ms)}`).join("  ")}`);

  for (const [group, c] of topGroups(s.groups)) {
    lines.push(`  check    ${group} ${c.count}× ${duration(c.ms)} (${pct(c.ms, checkMs)})${c.failed ? ` (${c.failed} failed)` : ""}, queued ${duration(c.queuedMs)}`);
  }

  for (const line of stageTableLines(stages ?? [])) {
    lines.push(`  stage    ${line}`);
  }

  for (const line of denialTableLines(denials ?? [])) {
    lines.push(`  denied   ${line}`);
  }

  return lines;
}

/** One plain-text line for a command row. */
export function commandLine(c: CommandRow): string {
  return `${c.label.padEnd(28)} ${c.source.padEnd(5)} ${c.cls.padEnd(9)} ${String(c.count).padStart(5)}× total ${duration(c.ms)} mean ${duration(c.count ? c.ms / c.count : 0)} worst ${duration(c.maxMs)}${c.failed ? ` ${c.failed} failed` : ""}${c.fulls[0] ? `  ${c.fulls[0]}` : ""}`;
}

/** Plain-text cost, compaction and subagent lines for a summary; empty when there is nothing to say. */
export function extraLines(s: Summary): string[] {
  const lines: string[] = [];
  const c = s.cost;

  if (c && c.priced + c.unpriced > 0) lines.push(`  cost     ${costLabel(c)} over ${c.priced + c.unpriced} turn${c.priced + c.unpriced === 1 ? "" : "s"}${c.priced ? `, ${formatUsdPerTurn(c.usd, c.priced)} per priced turn` : ""}`);
  const k = s.compaction;

  if (k && k.count) {
    const meanBefore = k.measured ? formatTokens(k.beforeSum / k.measured) : "n/a";
    const meanAfter = k.measured ? formatTokens(k.afterSum / k.measured) : "n/a";
    lines.push(`  compact  ${k.count}× (${k.auto} auto, ${k.manual} manual), context ${meanBefore} → ${meanAfter} mean, ${k.gaps ? `${(k.gapTurns / k.gaps).toFixed(1)} turns between` : "no gap yet"}`);
  }

  const a = s.subagents;

  if (a && a.count) lines.push(`  subagent ${a.count} run${a.count === 1 ? "" : "s"}, ${duration(a.ms)} (side by side), ${formatTokens(contextTokens(a.tokens) + a.tokens.output)} tokens over ${a.measured} measured, cost ${costLabel(a.cost)}`);

  return lines;
}

const contextTokens = (t: { input: number; cacheCreate: number; cacheRead: number }) => t.input + t.cacheCreate + t.cacheRead;

const formatUsdPerTurn = (usd: number, n: number) => `$${(usd / n).toFixed(3)}`;

/** Skills by tokens, biggest first: name, turns, tokens, output, cost. */
export function topSkillTokens(s: Summary): [string, Summary["skillTokens"][string]][] {
  return Object.entries(s.skillTokens ?? {}).sort(([a, x], [b, y]) => y.tokens - x.tokens || a.localeCompare(b));
}

/** Plain-text lines for the PR rows. */
export function prLines(rows: readonly PrRow[]): string[] {
  const ago = (ms?: number) => (ms === undefined ? "n/a" : duration(ms));

  return rows.map((p) => `${p.repo}#${p.number} ${p.state.padEnd(6)} ${p.ws}: ${p.turns} turns, cost ${p.costUsd === undefined ? "n/a" : `$${p.costUsd.toFixed(2)}`}${p.unpricedTurns ? ` (+${p.unpricedTurns} unpriced)` : ""}, reruns ${p.checkReruns}, commits after open ${p.commitsAfterOpen ?? "n/a"}; open→green ${ago(p.openToGreenMs)}, green→merge ${ago(p.greenToMergeMs)}, open→merge ${ago(p.openToMergeMs)}; review wait ${ago(p.reviewWaitMs)}, resolve ${ago(p.reviewResolveMs)}`);
}

/** Plain-text lines for the cycle rows. */
export function cycleLines(rows: readonly CycleRow[]): string[] {
  const ago = (ms?: number) => (ms === undefined ? "n/a" : duration(ms));

  return rows.map((c) => `${c.ws}${c.items.length ? ` (${c.items.join(", ")})` : ""}: created→first commit ${ago(c.toFirstCommitMs)}, →PR ${ago(c.toPrMs)}, →merge ${ago(c.toMergeMs)}, total ${ago(c.totalMs)}`);
}

const WAIT_CAUSE_LABEL: Record<WaitCause, string> = {
  [WaitCause.Heavy]: "heavy slot (heavy-max-parallel)",
  [WaitCause.HeadOfLine]: "behind a waiting heavy check",
  [WaitCause.Parallel]: "max-parallel",
  [WaitCause.Queue]: "queue order",
  [WaitCause.Load]: "load",
  [WaitCause.Cpu]: "CPU",
  [WaitCause.Overhead]: "queue bookkeeping",
  [WaitCause.Detached]: "detached run's inherited wait",
};

/** The recorded wait by cause, largest first, then the unattributed rest; empty when nothing waited. */
export function waitCauseText(waitsMs: WaitsMs, unattributedMs: number, untrackedMs = 0): string {
  const causes = WAIT_CAUSES.flatMap((c): [string, number][] => ((waitsMs[c] ?? 0) > 0 ? [[WAIT_CAUSE_LABEL[c], waitsMs[c] ?? 0]] : [])).toSorted((a, b) => b[1] - a[1]);
  const rest: [string, number][] = [["unattributed", unattributedMs], ["recorded before causes", untrackedMs]];
  const parts: [string, number][] = [...causes, ...rest.filter(([, ms]) => ms > 0)];

  return parts.map(([label, ms]) => `${label} ${duration(ms)}`).join(", ");
}

/** Plain-text check queue pressure by hour. */
export function pressureLines(p: CheckPressure): string[] {
  if (!p.runs) return [];
  const lines = [`queue: ${p.runs} runs, ${p.waited} waited ${duration(p.queuedMs)}, deepest queue ${p.maxDepth}${p.maxParallel !== undefined ? `; cap (max-parallel ${p.maxParallel}) ${duration(p.capMs)}, gate (load/CPU/order) ${duration(p.gateMs)}` : "; set check-queue.max-parallel for the cap/gate split"}`];

  // a perf.json written before the split has neither field
  const causes = waitCauseText(p.waitsMs ?? {}, p.unattributedMs ?? 0, p.untrackedMs ?? 0);

  if (causes) {
    lines.push(`wait by cause: ${causes}`);
  }

  for (const h of p.hours) {
    const heavyHeldMs = heavyWaitMs(h.waitsMs ?? {});
    lines.push(`  ${String(h.hour).padStart(2, "0")}h ${String(h.runs).padStart(4)} runs ${String(h.waited).padStart(4)} waited ${duration(h.queuedMs).padStart(8)} depth ${h.waited ? (h.depthSum / h.waited).toFixed(1) : "0"} (max ${h.maxDepth})${p.maxParallel !== undefined ? ` cap ${duration(h.capMs)} gate ${duration(h.gateMs)}` : ""}${heavyHeldMs ? ` heavy-held ${duration(heavyHeldMs)}` : ""}`);
  }

  return lines;
}
