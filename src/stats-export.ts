import { createHash } from "node:crypto";
import { type CheckRecord, checkFailed, type ReviewRecord, type CompactionRow, foldHistory, type HistoryRecord, type SubagentRow, type ToolSpan, type TurnRow, type WaitSpan, WaitKind } from "./history";
import type { WorkspaceLinks } from "./stats-links";
import { cacheHitRate, contextOf, type TokenTotals } from "./usage";
import { runSpans, runWait, type RunSpan, type WaitFacts } from "./check-pressure";
import type { PriceTable } from "./prices";
import { cycleRow, type PrRow, prRows } from "./pr-stats";
import { GROUP_OF, Stage, STAGES } from "./progress";
import { spanStats } from "./stage-stats";
import { denialRows } from "./denial";
import { errorRows } from "./engine-error-stats";
import { usageExportLines } from "./usage-export";
import type { Series } from "./usage-stats";
import type { WorkingHours } from "./working-hours";
import { latestPanels, reviewerMetrics } from "./review-metrics";
import { enrichReview, panelsOf } from "./review-enrich";

/**
 * `overbridge stats export`: the performance history as JSON lines for analysis. The format is documented in
 * docs/stats-export.md and versioned by `EXPORT_VERSION`; changes inside a version only add fields, attributes and
 * line types, so a reader that ignores what it does not know keeps working.
 *
 * Three line types, told apart by their top-level key:
 * - the manifest (`overbridge_export_version`), first;
 * - an OTLP/JSON `ExportTraceServiceRequest` (`resourceSpans`) per workspace session: a span per turn
 *   (OpenTelemetry GenAI `invoke_agent`), per tool call (`execute_tool`) and per wait on the user;
 * - a CTRF report (`reportFormat`) per `overbridge check` run;
 * - a mob-review panel (`review`): each reviewer's findings, from `overbridge review aggregate`;
 * - a stage span (`stage`): one stretch of a workspace in one lifecycle stage, with what it cost;
 * - a denial case (`denial`): one rule that refused tool calls, across the workspaces it hit.
 */

export const EXPORT_VERSION = 1;

/** Name of the instrumentation scope on every span. */
export const SCOPE_NAME = "overbridge.stats";

/** An OTLP/JSON `AnyValue`. */
type Any = { stringValue: string } | { intValue: string } | { doubleValue: number } | { boolValue: boolean } | { arrayValue: { values: Any[] } };

export interface KeyValue {
  key: string;
  value: Any;
}

/** Typed attribute constructors. Each gives no attribute for an undefined value, so an absent fact is absent, not 0 or "". */
const one = (key: string, value: Any | undefined): KeyValue[] => (value === undefined ? [] : [{ key, value }]);
const str = (key: string, v: string | undefined) => one(key, v === undefined ? undefined : { stringValue: v });
const int = (key: string, v: number | undefined) => one(key, v === undefined ? undefined : { intValue: String(Math.round(v)) });
const dbl = (key: string, v: number | undefined) => one(key, v === undefined ? undefined : { doubleValue: v });
const bool = (key: string, v: boolean | undefined) => one(key, v === undefined ? undefined : { boolValue: v });
const strs = (key: string, v: readonly string[]) => one(key, { arrayValue: { values: v.map((stringValue) => ({ stringValue })) } });
const ints = (key: string, v: readonly number[]) => one(key, { arrayValue: { values: v.map((n) => ({ intValue: String(n) })) } });
const flags = (key: string, v: readonly boolean[]) => one(key, { arrayValue: { values: v.map((boolValue) => ({ boolValue })) } });

/** The attributes, in the order given. */
export const attrs = (...parts: KeyValue[][]): KeyValue[] => parts.flat();

const nano = (ms: number) => String(BigInt(Math.round(ms)) * 1_000_000n);

const hex = (text: string, len: number) => createHash("sha256").update(text).digest("hex").slice(0, len);

export interface Span {
  traceId: string;
  spanId: string;
  parentSpanId?: string;
  name: string;
  /** 1: internal. */
  kind: 1;
  startTimeUnixNano: string;
  endTimeUnixNano: string;
  attributes: KeyValue[];
  /** 2: error. */
  status?: { code: 2 };
}

const OTEL_WAIT_KIND: Record<WaitKind, string> = {
  [WaitKind.Permission]: "blocked_permission",
  [WaitKind.Question]: "blocked_question",
  [WaitKind.Idle]: "idle",
  [WaitKind.Away]: "away",
};

const topModel = (models: Record<string, number>) => Object.entries(models).sort(([a, x], [b, y]) => y - x || a.localeCompare(b))[0]?.[0];

/** The attributes that tie a workspace to its repos, branches, PRs and work items. Arrays line up: entry n of each `overbridge.pr.*` is the same PR. */
export function linkAttributes(links: WorkspaceLinks | undefined, rows: readonly PrRow[] = []): KeyValue[] {
  if (!links) return [];
  const prs = links.repos.flatMap((r) => r.prs.map((p) => ({ r, p })));
  // rows line up with prs (same order); with none, the PR lifecycle attributes are left out
  const row = (i: number) => rows[i];
  const ms = (pick: (r: PrRow) => number | undefined) => ints("overbridge.pr.__", prs.map((_, i) => (row(i) ? (pick(row(i)!) ?? -1) : -1)));
  const named = (key: string, pick: (r: PrRow) => number | undefined) => (rows.length ? ms(pick).map((kv) => ({ ...kv, key })) : []);
  const times = (key: string, pick: (p: PrLinkLike) => string | undefined) => (rows.length ? strs(key, prs.map(({ p }) => pick(p) ?? "")) : []);

  return attrs(
    strs("overbridge.repo", links.repos.map((r) => r.slug ?? r.repo)),
    strs("overbridge.repo.name", links.repos.map((r) => r.repo)),
    strs("overbridge.branch", links.repos.flatMap((r) => (r.branch ? [r.branch] : []))),
    ints("overbridge.pr.number", prs.map(({ p }) => p.number)),
    strs("overbridge.pr.repo", prs.map(({ r }) => r.slug ?? r.repo)),
    strs("overbridge.pr.url", prs.map(({ p }) => p.url ?? "")),
    strs("overbridge.pr.state", prs.map(({ p }) => p.state ?? "unknown")),
    strs("overbridge.pr.merged_at", prs.map(({ p }) => p.mergedAt ?? "")),
    strs("overbridge.pr.stack_layer", prs.map(({ p }) => (p.layer ? `${p.layer.n}/${p.layer.of}` : ""))),
    flags("overbridge.pr.claimed", prs.map(({ r, p }) => r.claimedPr === p.number)),
    strs("overbridge.item.id", links.items.map((i) => i.id)),
    strs("overbridge.item.provider", links.items.map((i) => i.provider)),
    strs("overbridge.item.title", links.items.map((i) => i.title ?? "")),
    str("overbridge.links.json", JSON.stringify(links)),
    times("overbridge.pr.created_at", (p) => p.createdAt),
    times("overbridge.pr.ready_at", (p) => p.readyAt),
    times("overbridge.pr.first_green_at", (p) => p.firstGreenAt),
    times("overbridge.pr.first_review_at", (p) => p.firstReviewAt),
    times("overbridge.pr.approved_at", (p) => p.approvedAt),
    times("overbridge.pr.first_commit_at", (p) => p.firstCommitAt),
    // -1 is unknown in the integer arrays: OTLP arrays cannot hold a null
    named("overbridge.pr.open_to_green_ms", (r) => r.openToGreenMs),
    named("overbridge.pr.green_to_merge_ms", (r) => r.greenToMergeMs),
    named("overbridge.pr.open_to_merge_ms", (r) => r.openToMergeMs),
    named("overbridge.pr.review_wait_ms", (r) => r.reviewWaitMs),
    named("overbridge.pr.review_resolve_ms", (r) => r.reviewResolveMs),
    named("overbridge.pr.turns", (r) => r.turns),
    named("overbridge.pr.check_reruns", (r) => r.checkReruns),
    named("overbridge.pr.commits_after_open", (r) => r.commitsAfterOpen),
    rows.length ? strs("overbridge.pr.cost_usd", prs.map((_, i) => (row(i)?.costUsd === undefined ? "" : String(row(i)!.costUsd)))) : [],
    cycleAttributes(links),
  );
}

type PrLinkLike = WorkspaceLinks["repos"][number]["prs"][number];

/** The workspace's trip from creation to merge, as resource attributes. Each is absent when unknown. */
function cycleAttributes(links: WorkspaceLinks): KeyValue[] {
  const c = cycleRow(links);

  if (!c) return [];

  return attrs(
    strs("overbridge.cycle.item.id", c.items),
    str("overbridge.cycle.created_at", c.createdAt),
    str("overbridge.cycle.first_commit_at", c.firstCommitAt),
    str("overbridge.cycle.pr_opened_at", c.prOpenedAt),
    str("overbridge.cycle.merged_at", c.mergedAt),
    int("overbridge.cycle.to_first_commit_ms", c.toFirstCommitMs),
    int("overbridge.cycle.to_pr_ms", c.toPrMs),
    int("overbridge.cycle.to_merge_ms", c.toMergeMs),
    int("overbridge.cycle.total_ms", c.totalMs),
  );
}

/** A turn's tokens per model as one JSON string, since OTLP attributes cannot nest. */
const byModelJson = (byModel: Readonly<Record<string, TokenTotals>>) =>
  JSON.stringify(Object.fromEntries(Object.entries(byModel).map(([m, t]) => [m, { input: t.input, output: t.output, cacheCreate: t.cacheCreate, cacheCreate1h: t.cacheCreate1h, cacheRead: t.cacheRead, calls: t.calls }])));

function turnSpan(trace: string, ws: string, session: string, t: TurnRow): Span[] {
  const skills = [...new Set(t.calls.flatMap((c) => (c.tool === "Skill" && c.label ? [c.label] : [])))];
  const given = new Set<string>();
  const id = (what: string, at: number, n = 0) => hex(`${trace}|${what}|${at}|${n}`, 16);
  const turnId = id("turn", t.start);
  const u = t.usage;

  const turn: Span = {
    traceId: trace,
    spanId: turnId,
    name: "invoke_agent",
    kind: 1,
    startTimeUnixNano: nano(t.start),
    endTimeUnixNano: nano(t.end),
    attributes: attrs(
      str("gen_ai.operation.name", "invoke_agent"),
      str("gen_ai.provider.name", "anthropic"),
      str("gen_ai.request.model", u ? topModel(u.models) : undefined),
      int("gen_ai.usage.input_tokens", u?.input),
      int("gen_ai.usage.output_tokens", u?.output),
      int("gen_ai.usage.cache_creation.input_tokens", u?.cacheCreate),
      int("gen_ai.usage.cache_read.input_tokens", u?.cacheRead),
      int("overbridge.usage.input_total_tokens", u ? contextOf(u) : undefined),
      int("overbridge.usage.cache_creation_1h_tokens", u?.cacheCreate1h),
      int("overbridge.usage.thinking_tokens", u?.thinking),
      int("overbridge.usage.calls", u?.calls),
      int("overbridge.usage.sidechain_calls", u?.sidechainCalls),
      int("overbridge.usage.web_search_requests", u?.webSearch),
      int("overbridge.usage.web_fetch_requests", u?.webFetch),
      dbl("overbridge.usage.cache_hit_rate", u ? cacheHitRate(u) : undefined),
      u ? strs("overbridge.usage.models", Object.entries(u.models).map(([m, n]) => `${m}=${n}`)) : [],
      str("overbridge.usage.by_model", u?.byModel ? byModelJson(u.byModel) : undefined),
      int("overbridge.context.tokens", u?.lastContext),
      int("overbridge.context.peak_tokens", u?.peakContext),
      dbl("overbridge.cost.usd", t.costUsd),
      str("overbridge.workspace", ws),
      str("overbridge.session.id", session),
      int("overbridge.turn.index", t.index),
      int("overbridge.turn.tool_calls", t.calls.length),
      int("overbridge.turn.tool_failures", t.calls.filter((c) => c.failed).length),
      int("overbridge.turn.gap_before_ms", t.before ? t.before.end - t.before.start : undefined),
      int("overbridge.turn.working_ms", t.workingMs),
      int("overbridge.turn.tool_ms", t.toolMs),
      int("overbridge.turn.blocked_ms", t.permissionMs + t.questionMs),
      int("overbridge.turn.permission_ms", t.permissionMs),
      int("overbridge.turn.question_ms", t.questionMs),
      bool("overbridge.turn.interrupted_before", t.interruptedBefore),
    ),
  };

  const call = (c: ToolSpan, n: number): Span => {
    const span: Span = {
      traceId: trace,
      spanId: id("tool", c.start, n),
      parentSpanId: turnId,
      name: "execute_tool",
      kind: 1,
      startTimeUnixNano: nano(c.start),
      endTimeUnixNano: nano(c.end),
      attributes: attrs(
        str("gen_ai.operation.name", "execute_tool"),
        str("gen_ai.tool.name", c.tool),
        str("overbridge.tool.cls", c.cls),
        str("overbridge.tool.label", c.label),
        int("overbridge.tool.out_chars", c.outChars),
        int("overbridge.tool.err_chars", c.errChars),
        int("overbridge.tool.out_lines", c.outLines),
        str("overbridge.tool.fail", c.fail),
      ),
    };

    // the turn's tokens and cost, split equally between the skills it invoked, on each skill's first call
    if (c.tool === "Skill" && c.label && u && !given.has(c.label)) {
      given.add(c.label);
      span.attributes.push(...attrs(int("overbridge.skill.tokens", (contextOf(u) + u.output) / skills.length), dbl("overbridge.skill.cost_usd", t.costUsd === undefined ? undefined : t.costUsd / skills.length)));
    }

    if (c.failed) span.status = { code: 2 };

    return span;
  };

  const wait = (w: WaitSpan, n: number, parent?: string): Span => {
    const span: Span = {
      traceId: trace,
      spanId: id("wait", w.start, n),
      name: "overbridge.wait",
      kind: 1,
      startTimeUnixNano: nano(w.start),
      endTimeUnixNano: nano(w.end),
      attributes: attrs(str("overbridge.wait.kind", OTEL_WAIT_KIND[w.kind]), str("overbridge.wait.tool", w.tool), str("overbridge.workspace", ws), str("overbridge.session.id", session)),
    };

    if (parent) span.parentSpanId = parent;

    return span;
  };

  return [...(t.before ? [wait(t.before, 0)] : []), turn, ...t.calls.map(call), ...t.waits.map((w, n) => wait(w, n + 1, turnId))];
}

/** What the trace lines read besides history: prices, and how idle the workspace is. */
export interface TraceExtras {
  prices?: PriceTable | undefined;
  idle?: { days: number; candidate: boolean } | undefined;
}

function compactionSpan(trace: string, ws: string, session: string, c: CompactionRow): Span {
  return {
    traceId: trace,
    spanId: hex(`${trace}|compaction|${c.at}`, 16),
    name: "overbridge.compaction",
    kind: 1,
    startTimeUnixNano: nano(c.at),
    endTimeUnixNano: nano(c.at),
    attributes: attrs(str("overbridge.compaction.trigger", c.trigger), int("overbridge.compaction.context_before_tokens", c.before), int("overbridge.compaction.context_after_tokens", c.after), int("overbridge.compaction.turns_since_previous", c.turnsSincePrevious), str("overbridge.workspace", ws), str("overbridge.session.id", session)),
  };
}

function subagentSpan(trace: string, ws: string, session: string, s: SubagentRow): Span {
  const u = s.usage;

  return {
    traceId: trace,
    spanId: hex(`${trace}|subagent|${s.agent}`, 16),
    name: "overbridge.subagent",
    kind: 1,
    startTimeUnixNano: nano(s.start ?? s.end),
    endTimeUnixNano: nano(s.end),
    attributes: attrs(
      str("overbridge.subagent.id", s.agent),
      str("overbridge.subagent.type", s.type),
      int("overbridge.subagent.duration_ms", s.durationMs),
      int("gen_ai.usage.input_tokens", u?.input),
      int("gen_ai.usage.output_tokens", u?.output),
      int("gen_ai.usage.cache_creation.input_tokens", u?.cacheCreate),
      int("gen_ai.usage.cache_read.input_tokens", u?.cacheRead),
      int("overbridge.usage.calls", u?.calls),
      u ? strs("overbridge.usage.models", Object.entries(u.models).map(([m, n]) => `${m}=${n}`)) : [],
      dbl("overbridge.cost.usd", s.costUsd),
      str("overbridge.workspace", ws),
      str("overbridge.session.id", session),
    ),
  };
}

/** The OTLP request lines for one workspace: a trace per session. */
export function traceLines(ws: string, records: readonly HistoryRecord[], links: WorkspaceLinks | undefined, awayAfterMs?: number, extras: TraceExtras = {}): object[] {
  const { turns, compactions, subagents, summary } = foldHistory(records, awayAfterMs, extras.prices);
  const sessions = new Map<string, TurnRow[]>();
  const keyOfTurn = (t: TurnRow) => t.session ?? "unknown";

  for (const t of turns) sessions.set(keyOfTurn(t), [...(sessions.get(keyOfTurn(t)) ?? []), t]);

  // a compaction or subagent belongs to the session of the turn that started before it
  const sessionAt = (at: number, own?: string): string => {
    const before = [...turns].reverse().find((t) => t.start <= at) ?? turns[0];

    return own ?? (before ? keyOfTurn(before) : "unknown");
  };

  const extraSpans = new Map<string, { compactions: CompactionRow[]; subagents: SubagentRow[] }>();
  const bucket = (k: string) => extraSpans.get(k) ?? extraSpans.set(k, { compactions: [], subagents: [] }).get(k)!;

  for (const c of compactions) bucket(sessionAt(c.at, c.session)).compactions.push(c);

  for (const s of subagents) bucket(sessionAt(s.end)).subagents.push(s);

  for (const k of extraSpans.keys()) if (!sessions.has(k)) sessions.set(k, []);

  const rows = prRows(ws, records, links, extras.prices);

  return [...sessions].map(([session, list]) => {
    const trace = hex(`${ws}|${session}`, 32);
    const extra = extraSpans.get(session);
    const priced = list.filter((t) => t.costUsd !== undefined);
    const sessionCost = priced.length ? priced.reduce((n, t) => n + t.costUsd!, 0) : undefined;
    const unpriced = list.filter((t) => t.usage && t.costUsd === undefined).length;

    return {
      resourceSpans: [
        {
          resource: {
            attributes: attrs(
              str("service.name", "overbridge"),
              str("overbridge.workspace", ws),
              str("overbridge.session.id", session),
              str("overbridge.agent", links?.agent ?? "claude"),
              dbl("overbridge.cost.usd", sessionCost),
              int("overbridge.cost.unpriced_turns", list.some((t) => t.usage) ? unpriced : undefined),
              dbl("overbridge.workspace.cost_usd", summary.cost.priced ? summary.cost.usd : undefined),
              int("overbridge.compaction.count", extra?.compactions.length),
              int("overbridge.subagent.count", extra?.subagents.length),
              extras.idle ? attrs(dbl("overbridge.idle.days", extras.idle.days), one("overbridge.idle.candidate", { boolValue: extras.idle.candidate })) : [],
              linkAttributes(links, rows),
            ),
          },
          scopeSpans: [
            {
              scope: { name: SCOPE_NAME, version: String(EXPORT_VERSION) },
              spans: [...list.flatMap((t) => turnSpan(trace, ws, session, t)), ...(extra?.compactions ?? []).map((c) => compactionSpan(trace, ws, session, c)), ...(extra?.subagents ?? []).map((s) => subagentSpan(trace, ws, session, s))],
            },
          ],
        },
      ],
    };
  });
}

/** CTRF's status for a check run: a killed run is neither a pass nor a failure of the command. */
export const ctrfStatus = (r: Pick<CheckRecord, "exit" | "killed">): "passed" | "failed" | "other" => (r.killed ? "other" : checkFailed(r) ? "failed" : "passed");

/** A CTRF report for one `overbridge check` run. `start` and `stop` are epoch ms, as CTRF has them. */
export function ctrfReport(ws: string, r: CheckRecord, now: number, fullCommand = false, wait?: WaitFacts) {
  const status = ctrfStatus(r);
  const start = r.at - r.runMs;
  const extra = { cls: r.cls, command: fullCommand ? (r.full ?? r.command) : r.command, exit: r.exit, queue_ms: r.queuedMs, killed: r.killed === true, queue_depth: wait?.depth, cap_wait_ms: wait?.capMs, gate_wait_ms: wait?.gateMs, nx_hit: r.nx?.hit, nx_miss: r.nx?.miss, nx_replay: r.nx?.replay, nx_startup_ms: r.nx?.startupMs, nx_daemon: r.nx?.daemon };

  return {
    reportFormat: "CTRF",
    specVersion: "0.0.0",
    reportId: hex(`${ws}|check|${r.at}|${r.repo}|${r.command}`, 32).replace(/^(.{8})(.{4})(.{4})(.{4})(.{12}).*$/, "$1-$2-$3-$4-$5"),
    timestamp: new Date(now).toISOString(),
    generatedBy: "overbridge",
    results: {
      tool: { name: "overbridge check" },
      summary: { tests: 1, passed: status === "passed" ? 1 : 0, failed: status === "failed" ? 1 : 0, pending: 0, skipped: 0, other: status === "other" ? 1 : 0, start, stop: r.at },
      tests: [
        {
          name: r.group ?? r.command,
          status,
          duration: r.runMs,
          suite: r.repo,
          extra,
        },
      ],
      extra: { workspace: ws, repo: r.repo, queue_ms: r.queuedMs },
    },
  };
}

export interface Manifest {
  overbridge_export_version: number;
  type: "manifest";
  exported_at: string;
  since?: string;
  generator?: string;
  workspaces: string[];
}

export interface ExportInput {
  /** Each workspace's records inside the window, and its links. */
  workspaces: readonly { ws: string; records: readonly HistoryRecord[]; all?: readonly HistoryRecord[] | undefined; links?: WorkspaceLinks | undefined; idle?: { days: number; candidate: boolean } | undefined }[];
  /** The root config's price table; none means no cost attributes. */
  prices?: PriceTable | undefined;
  /** `check-queue.max-parallel`, for the cap/gate split of queue waits. */
  maxParallel?: number | undefined;
  now: number;
  /** Start of the window, epoch ms; undefined for all history. */
  since?: number | undefined;
  generator?: string;
  /** Put each check's whole (redacted) command line in the report, not the short label. */
  fullCommands?: boolean | undefined;
  /** The usage series and the longest gap a sample covers; none leaves the `usage` and `machine` lines out. */
  usage?: { series: Series; gapMs: number; workingHours?: WorkingHours | undefined } | undefined;
  /** The engine's `engine-error` records; none leaves the `error` lines out. */
  errors?: readonly HistoryRecord[] | undefined;
}

export interface ReviewLine {
  review: Omit<ReviewRecord, "kind" | "at"> & { workspace: string; time: string };
}

/** A mob-review panel as an export line: the history record, its time as ISO 8601. */
export function reviewLine(ws: string, r: ReviewRecord): ReviewLine {
  const { kind: _kind, at, ...rest } = r;

  return { review: { workspace: ws, time: new Date(at).toISOString(), ...rest } };
}

export interface StageLine {
  stage: {
    workspace: string;
    stage: string;
    group?: string;
    /** 1 the first time the workspace entered the stage, 2 the next, and so on. */
    entry: number;
    from?: string;
    cell?: string;
    start: string;
    end: string;
    /** True for the last span, still running at export time. */
    open: boolean;
    wall_ms: number;
    turns: number;
    turn_ms: number;
    model_ms: number;
    tool_ms: number;
    permission_ms: number;
    question_ms: number;
    idle_ms: number;
    away_ms: number;
    external_wait_ms: number;
    tool_calls: number;
    input_tokens: number;
    output_tokens: number;
    cache_read_tokens: number;
    cache_creation_tokens: number;
    /** Absent when no turn in the span had a price. */
    cost_usd?: number;
    unpriced_turns: number;
    checks: number;
    check_failures: number;
    check_queue_ms: number;
    check_run_ms: number;
    subagents: number;
    subagent_tokens: number;
    /** Absent when no subagent in the span had a price. */
    subagent_cost_usd?: number;
  };
}

/** One export line per stage span of `ws` inside the window. Spans come from the whole history, since a stage entered before the window still owns the time inside it. */
export function stageExportLines(ws: string, all: readonly HistoryRecord[], now: number, since = 0, prices?: PriceTable): StageLine[] {
  const spans = spanStats(all, now, since, prices);

  return spans.map(({ span, stats: s }, i) => {
    const line: StageLine["stage"] = {
      workspace: ws,
      stage: span.stage,
      entry: span.entry,
      start: new Date(span.start).toISOString(),
      end: new Date(span.end).toISOString(),
      // a merged span is closed at the merge, so only a span still running to the export time is open
      open: i === spans.length - 1 && span.end >= now && span.stage !== Stage.Merged,
      wall_ms: s.wallMs,
      turns: s.turns,
      turn_ms: s.turnMs,
      model_ms: s.modelMs,
      tool_ms: s.toolMs,
      permission_ms: s.permissionMs,
      question_ms: s.questionMs,
      idle_ms: s.idleMs,
      away_ms: s.awayMs,
      external_wait_ms: s.externalWaitMs,
      tool_calls: s.toolCalls,
      input_tokens: s.inputTokens,
      output_tokens: s.outputTokens,
      cache_read_tokens: s.cacheReadTokens,
      cache_creation_tokens: s.cacheCreateTokens,
      unpriced_turns: s.unpricedTurns,
      checks: s.checks,
      check_failures: s.checkFailures,
      check_queue_ms: s.checkQueueMs,
      check_run_ms: s.checkRunMs,
      subagents: s.subagents,
      subagent_tokens: s.subagentTokens,
    };

    if (s.pricedTurns > 0) {
      line.cost_usd = s.costUsd;
    }

    if (s.pricedSubagents > 0) {
      line.subagent_cost_usd = s.subagentCostUsd;
    }

    const known = STAGES.find((x): x is Stage => x === span.stage);

    if (known) {
      line.group = GROUP_OF[known];
    }

    if (span.from !== undefined) {
      line.from = span.from;
    }

    if (span.cell !== undefined) {
      line.cell = span.cell;
    }

    return { stage: line };
  });
}

export interface DenialLine {
  denial: {
    source: string;
    rule: string;
    reason: string;
    count: number;
    /** How many workspaces it hit, and which. */
    workspaces: number;
    workspace_names: string[];
    tools: string[];
    command_classes: string[];
    first_seen: string;
    last_seen: string;
  };
}

/** One export line per denial case (source and rule) in the window, most refused first. */
export function denialExportLines(workspaces: readonly { ws: string; records: readonly HistoryRecord[] }[], since = 0): DenialLine[] {
  return denialRows(workspaces, since).map((r) => ({
    denial: {
      source: r.source,
      rule: r.rule,
      reason: r.reason,
      count: r.count,
      workspaces: r.workspaces.length,
      workspace_names: r.workspaces,
      tools: r.tools,
      command_classes: r.commandClasses,
      first_seen: new Date(r.firstAt).toISOString(),
      last_seen: new Date(r.lastAt).toISOString(),
    },
  }));
}

export interface ErrorLine {
  error: {
    component: string;
    message: string;
    fingerprint: string;
    count: number;
    first_seen: string;
    last_seen: string;
    workspaces: number;
    workspace_names: string[];
    build?: string;
    frame?: string;
    stack?: string;
    fatal: boolean;
  };
}

/** One export line per internal-error fingerprint in the window (`src/engine-error-stats.ts`), most frequent first. */
export function errorExportLines(records: readonly HistoryRecord[], since = 0): ErrorLine[] {
  return errorRows(records, since).map((r) => {
    const line: ErrorLine["error"] = { component: r.component, message: r.message, fingerprint: r.fp, count: r.count, first_seen: new Date(r.firstAt).toISOString(), last_seen: new Date(r.lastAt).toISOString(), workspaces: r.workspaces.length, workspace_names: r.workspaces, fatal: r.fatal };

    if (r.build) line.build = r.build;

    if (r.frame) line.frame = r.frame;

    if (r.stack) line.stack = r.stack;

    return { error: line };
  });
}

export interface ReviewerLine {
  reviewer: {
    name: string;
    runs: number;
    failed: number;
    skipped: number;
    skipped_rate: number;
    total_ms: number;
    median_ms?: number;
    p95_ms?: number;
    found: number;
    found_change_requested: number;
    found_nit: number;
    found_future: number;
    kept: number;
    useful: number;
    hit_rate: number;
    fixed_rate?: number;
    duplicate_rate?: number;
    useful_per_minute?: number;
    useful_per_usd?: number;
    cost_usd?: number;
    verdict?: string;
  };
}

/** One export line per mob-review reviewer (a persona, or `code-review`) over the window's panels, across the exported workspaces. */
export function reviewerExportLines(workspaces: readonly { ws: string; records: readonly HistoryRecord[] }[], since = 0, prices?: PriceTable): ReviewerLine[] {
  const panels = latestPanels(workspaces.flatMap(({ ws, records }) => panelsOf(ws, records, prices)), { since });

  return reviewerMetrics(panels).map((m) => {
    const line: ReviewerLine["reviewer"] = { name: m.name, runs: m.runs, failed: m.failed, skipped: m.skipped, skipped_rate: m.skippedRate, total_ms: m.totalMs, found: m.foundTotal, found_change_requested: m.found.changeRequested, found_nit: m.found.nit, found_future: m.found.future, kept: m.kept, useful: m.useful, hit_rate: m.hitRate };

    if (m.medianMs !== undefined) line.median_ms = m.medianMs;

    if (m.p95Ms !== undefined) line.p95_ms = m.p95Ms;

    if (m.fixedRate !== undefined) line.fixed_rate = m.fixedRate;

    if (m.duplicateRate !== undefined) line.duplicate_rate = m.duplicateRate;

    if (m.usefulPerMin !== undefined) line.useful_per_minute = m.usefulPerMin;

    if (m.usefulPerUsd !== undefined) line.useful_per_usd = m.usefulPerUsd;

    if (m.costUsd !== undefined) line.cost_usd = m.costUsd;

    if (m.verdict) line.verdict = m.verdict;

    return { reviewer: line };
  });
}

/** Every line of an export, manifest first. Pure. */
export function buildExport(input: ExportInput): object[] {
  const { workspaces, now } = input;

  const manifest: Manifest = { overbridge_export_version: EXPORT_VERSION, type: "manifest", exported_at: new Date(now).toISOString(), workspaces: workspaces.map((w) => w.ws) };

  if (input.since !== undefined) manifest.since = new Date(input.since).toISOString();

  if (input.generator) manifest.generator = input.generator;

  // every workspace's runs share one queue, so depth and waits are read across all of them
  const spans: RunSpan[] = workspaces.flatMap((w) => runSpans(w.ws, w.records));

  const lines = workspaces.flatMap((w) => [
    ...traceLines(w.ws, w.records, w.links, undefined, { prices: input.prices, idle: w.idle }),
    ...w.records.flatMap((r) => (r.kind === "check" ? [ctrfReport(w.ws, r, now, input.fullCommands, runWait(spans, r, w.ws, input.maxParallel))] : [])),
    ...w.records.flatMap((r) => (r.kind === "review" ? [reviewLine(w.ws, enrichReview(r, w.records, input.prices))] : [])),
    ...stageExportLines(w.ws, w.all ?? w.records, now, input.since, input.prices),
  ]);

  return [manifest, ...lines, ...denialExportLines(workspaces, input.since), ...errorExportLines(input.errors ?? [], input.since), ...reviewerExportLines(workspaces, input.since, input.prices), ...(input.usage ? usageExportLines(input.usage.series, now, input.since, input.usage.gapMs, input.usage.workingHours) : [])];
}
