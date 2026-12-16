import { type CheckRecord, checkFailed, foldHistory, type HistoryRecord, type StageRecord, type SubagentRow, type TurnRow, WaitKind } from "./history";
import type { PriceTable } from "./prices";
import { contextOf } from "./usage";
import { Stage, STAGE_LABEL, STAGES } from "./progress";

/**
 * Where a workspace's time, turns, tokens and checks went per lifecycle stage. The `stage` records split the history
 * into spans; each turn, check run and subagent counts against the span it started in. Pure.
 */

/** Before the first `stage` record, the stage is not known. */
export const UNKNOWN_STAGE = "unknown";

/** Stages in lifecycle order, unknown first: the order the perf tab lists them in. */
export const STAGE_ORDER: readonly string[] = [UNKNOWN_STAGE, ...STAGES];

/** A stage's words, such as `CI fixes`; a stage this build does not know shows as recorded. */
export const stageLabel = (stage: string): string => {
  const known = STAGES.find((s): s is Stage => s === stage);

  return known ? STAGE_LABEL[known] : stage;
};

/** One stretch of time in one stage. */
export interface StageSpan {
  stage: string;
  start: number;
  end: number;
  /** 1 the first time the workspace enters this stage, 2 the next, and so on. */
  entry: number;
  from?: string;
  /** The stage's cell state when it was entered. */
  cell?: string;
}

/** What one span, or every span of one stage, cost. */
interface StageStats {
  wallMs: number;
  turns: number;
  /** Prompt to stop, added up. */
  turnMs: number;
  /** Turn time not in a tool or blocked on the user: the model working. */
  modelMs: number;
  toolMs: number;
  permissionMs: number;
  questionMs: number;
  /** Gaps between turns under `AWAY_AFTER_MS`, and over it. */
  idleMs: number;
  awayMs: number;
  toolCalls: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreateTokens: number;
  costUsd: number;
  /** Turns with a price, so `costUsd` means something only when this is above 0. */
  pricedTurns: number;
  /** Turns with tokens but no price, so `costUsd` leaves them out. */
  unpricedTurns: number;
  checks: number;
  checkFailures: number;
  checkQueueMs: number;
  checkRunMs: number;
  subagents: number;
  subagentTokens: number;
  subagentCostUsd: number;
  pricedSubagents: number;
  /** Wall time with no turn and no check: CI, reviewers, or you. */
  externalWaitMs: number;
}

export interface StageTally extends StageStats {
  stage: string;
  /** Times the workspace entered the stage. */
  entries: number;
  /** Entries after the first: the stage came back, such as a second round of CI fixes. */
  reentries: number;
}

const emptyStats = (): StageStats => ({
  wallMs: 0,
  turns: 0,
  turnMs: 0,
  modelMs: 0,
  toolMs: 0,
  permissionMs: 0,
  questionMs: 0,
  idleMs: 0,
  awayMs: 0,
  toolCalls: 0,
  inputTokens: 0,
  outputTokens: 0,
  cacheReadTokens: 0,
  cacheCreateTokens: 0,
  costUsd: 0,
  pricedTurns: 0,
  unpricedTurns: 0,
  checks: 0,
  checkFailures: 0,
  checkQueueMs: 0,
  checkRunMs: 0,
  subagents: 0,
  subagentTokens: 0,
  subagentCostUsd: 0,
  pricedSubagents: 0,
  externalWaitMs: 0,
});

// SAFETY: emptyStats() lists every StageStats field and nothing else, so its keys are exactly keyof StageStats
const STAT_KEYS = Object.keys(emptyStats()) as (keyof StageStats)[];

/** `a` plus `b`, field by field. */
const addStats = (a: StageStats, b: StageStats): StageStats =>
  STAT_KEYS.reduce((sum, k) => {
    sum[k] = a[k] + b[k];

    return sum;
  }, emptyStats());

/** The spans of `records`, oldest first, the last one open until `now` unless the work merged. A record that repeats the current stage starts nothing. */
export function stageSpans(records: readonly HistoryRecord[], now: number): StageSpan[] {
  const sorted = records.toSorted((a, b) => a.at - b.at);
  const marks = sorted.filter((r): r is StageRecord => r.kind === "stage").filter((m, i, all) => i === 0 || all[i - 1]!.stage !== m.stage);
  // a check record is written when it ends, so its run started earlier
  const starts = sorted.map((r) => (r.kind === "check" ? r.at - r.runMs : r.at));
  const firstAt = starts.length ? Math.min(...starts) : undefined;
  const lead: StageSpan[] = firstAt !== undefined && (marks[0] === undefined || firstAt < marks[0].at) ? [{ stage: UNKNOWN_STAGE, start: firstAt, end: marks[0]?.at ?? now, entry: 1 }] : [];

  const spans = marks.map((m, i): StageSpan => {
    const entry = marks.slice(0, i + 1).filter((x) => x.stage === m.stage).length;
    // merged is the end of the work, so its span takes no time however long the workspace stays or whatever comes after
    const end = m.stage === Stage.Merged ? m.at : (marks[i + 1]?.at ?? Math.max(now, m.at));
    const span: StageSpan = { stage: m.stage, start: m.at, end, entry };

    if (m.from !== undefined) {
      span.from = m.from;
    }

    if (m.cell !== undefined) {
      span.cell = m.cell;
    }

    return span;
  });

  return [...lead, ...spans];
}

const within = (span: Pick<StageSpan, "start" | "end">, at: number) => at >= span.start && at < span.end;

/** How much of `span` the turns cover, each moment counted once, whichever span a turn started in. */
function overlapMs(span: Pick<StageSpan, "start" | "end">, turns: readonly Pick<TurnRow, "start" | "end">[]): number {
  const cut = turns
    .flatMap((t) => {
      const start = Math.max(t.start, span.start);
      const end = Math.min(t.end, span.end);

      return end > start ? [{ start, end }] : [];
    })
    .toSorted((a, b) => a.start - b.start);

  return cut.reduce(
    (acc, t) => {
      const start = Math.max(t.start, acc.reach);

      return { total: acc.total + Math.max(0, t.end - start), reach: Math.max(acc.reach, t.end) };
    },
    { total: 0, reach: span.start },
  ).total;
}

/** The wait before the turn, when it was of `kind`. */
const waitBefore = (t: TurnRow, kind: WaitKind): number => (t.before?.kind === kind ? t.before.end - t.before.start : 0);

function tokenStats(t: TurnRow): Pick<StageStats, "inputTokens" | "outputTokens" | "cacheReadTokens" | "cacheCreateTokens" | "costUsd" | "pricedTurns" | "unpricedTurns"> {
  const u = t.usage;

  return {
    inputTokens: u ? contextOf(u) : 0,
    outputTokens: u?.output ?? 0,
    cacheReadTokens: u?.cacheRead ?? 0,
    cacheCreateTokens: u?.cacheCreate ?? 0,
    costUsd: t.costUsd ?? 0,
    pricedTurns: t.costUsd === undefined ? 0 : 1,
    unpricedTurns: u && t.costUsd === undefined ? 1 : 0,
  };
}

function turnStats(t: TurnRow): StageStats {
  return {
    ...emptyStats(),
    turns: 1,
    turnMs: t.durationMs,
    modelMs: t.workingMs,
    toolMs: t.toolMs,
    permissionMs: t.permissionMs,
    questionMs: t.questionMs,
    idleMs: waitBefore(t, WaitKind.Idle),
    awayMs: waitBefore(t, WaitKind.Away),
    toolCalls: t.calls.length,
    ...tokenStats(t),
  };
}

const checkStats = (r: CheckRecord): StageStats => ({ ...emptyStats(), checks: 1, checkFailures: checkFailed(r) ? 1 : 0, checkQueueMs: r.queuedMs, checkRunMs: r.runMs });

const subagentStats = (s: SubagentRow): StageStats => ({ ...emptyStats(), subagents: 1, subagentTokens: s.usage ? contextOf(s.usage) + s.usage.output : 0, subagentCostUsd: s.costUsd ?? 0, pricedSubagents: s.costUsd === undefined ? 0 : 1 });

/** The span from `span.start` to `span.end`, cut to start no earlier than `since`; undefined when nothing is left. */
const clip = (span: StageSpan, since: number): StageSpan | undefined => (span.end <= since ? undefined : { ...span, start: Math.max(span.start, since) });

/** One span's cost; `entered` is false for a span that began before the window and was cut to it. */
export interface SpanStats {
  span: StageSpan;
  stats: StageStats;
  entered?: boolean;
}

/** Each span (cut to the window from `since`) with what it cost. */
export function spanStats(records: readonly HistoryRecord[], now: number, since = 0, prices?: PriceTable): SpanStats[] {
  const { turns, subagents } = foldHistory(records, undefined, prices);
  const checks = records.filter((r): r is CheckRecord => r.kind === "check");

  return stageSpans(records, now).flatMap((whole) => {
    const span = clip(whole, since);

    if (!span) {
      return [];
    }

    const parts = [
      ...turns.flatMap((t) => (within(span, t.start) ? [turnStats(t)] : [])),
      ...checks.flatMap((c) => (within(span, c.at - c.runMs) ? [checkStats(c)] : [])),
      ...subagents.flatMap((s) => (within(span, s.start ?? s.end) ? [subagentStats(s)] : [])),
    ];

    const sum = parts.reduce(addStats, emptyStats());
    const wallMs = span.end - span.start;
    // checks mostly run inside turns, so only turn time comes off the wall time, counted where it overlaps the span
    const externalWaitMs = Math.max(0, wallMs - overlapMs(span, turns));

    return [{ span, stats: { ...sum, wallMs, externalWaitMs }, entered: whole.start >= since }];
  });
}

/** Every stage's spans added up, in the order the stages were first entered. Only spans that began in the window count as entries; a re-entry is one that came back to a stage. */
export function stageTallies(perSpan: readonly SpanStats[]): StageTally[] {
  const order = [...new Set(perSpan.map((s) => s.span.stage))];

  return order.map((stage) => {
    const mine = perSpan.filter((s) => s.span.stage === stage);
    const entered = mine.filter((s) => s.entered !== false);
    const reentries = entered.filter((s) => s.span.entry > 1).length;

    return { stage, entries: entered.length, reentries, ...mine.map((s) => s.stats).reduce(addStats, emptyStats()) };
  });
}

/** Several workspaces' tallies merged per stage, ordered by `order` (stages not in it last). */
export function mergeTallies(lists: readonly (readonly StageTally[])[], order: readonly string[] = []): StageTally[] {
  const all = lists.flat();
  const stages = [...new Set(all.map((t) => t.stage))].toSorted((a, b) => rank(order, a) - rank(order, b));

  return stages.map((stage) => {
    const mine = all.filter((t) => t.stage === stage);

    return { stage, entries: mine.reduce((n, t) => n + t.entries, 0), reentries: mine.reduce((n, t) => n + t.reentries, 0), ...mine.reduce<StageStats>(addStats, emptyStats()) };
  });
}

const rank = (order: readonly string[], stage: string) => {
  const i = order.indexOf(stage);

  return i < 0 ? order.length : i;
};
