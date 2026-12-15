import type { ClaudeRecord, HistoryRecord, HookImpl, HookName, HookRecord } from "./history";
import { percentile } from "./review-metrics";
import { type ShadowRecord, type ShadowSummary, shadowLine, shadowSummary } from "./shadow-stats";

/**
 * Hook latency, folded at read time from the `HookRecord`s each hook process writes: p50/p95/max per hook and event, the slowest
 * single runs with the stage that took most, and the tool calls whose PreToolUse never recorded (a hook killed at its timeout, or
 * one that never started, leaves no record: the PostToolUse that follows shows it). Pure.
 */

export interface HookRow {
  hook: HookName;
  event: string;
  impl: HookImpl;
  runs: number;
  p50: number;
  p95: number;
  max: number;
  /** The p95 of the time before the hook's own code ran: the runtime boot and the imports. */
  bootP95: number;
  blocked: number;
  errors: number;
  /** The stage that took longest in the slowest run. */
  worstStage: string;
}

export interface Offender {
  ws: string;
  at: number;
  hook: HookName;
  impl: HookImpl;
  event: string;
  tool?: string;
  ms: number;
  /** The part of the run that took longest: a named stage, `boot`, or `other` for time no stage covers. */
  stage: string;
  stageMs: number;
}

/** Records tagged with the workspace they came from. */
export interface WsHookRecord {
  ws: string;
  record: HookRecord;
}

export const hookRecords = (ws: string, records: readonly HistoryRecord[]): WsHookRecord[] => records.flatMap((r) => (r.kind === "hook" ? [{ ws, record: r }] : []));

export interface Dominant {
  stage: string;
  ms: number;
}

/** The part of a run that took the longest. */
export function dominantStage(r: Pick<HookRecord, "ms" | "boot" | "stages">): Dominant {
  const staged = Object.values(r.stages).reduce((a, b) => a + b, 0);
  const parts: [string, number][] = [["boot", r.boot], ...Object.entries(r.stages), ["other", Math.max(0, r.ms - r.boot - staged)]];
  let best = parts[0]!;

  for (const p of parts) if (p[1] > best[1]) best = p;

  return { stage: best[0], ms: best[1] };
}

/** A record from before `impl` existed ran in TypeScript. */
const implOf = (r: Pick<HookRecord, "impl">): HookImpl => r.impl ?? "ts";

const groupKey = (hook: string, event: string, impl: HookImpl) => `${hook}\0${event}\0${impl}`;

/** One row per hook and event, slowest p95 first. */
export function hookRows(all: readonly WsHookRecord[]): HookRow[] {
  const groups = new Map<string, HookRecord[]>();

  for (const { record } of all) {
    const key = groupKey(record.hook, record.event, implOf(record));
    const group = groups.get(key);

    if (group) group.push(record);
    else groups.set(key, [record]);
  }

  return [...groups.values()]
    .map((rs): HookRow => {
      const times = rs.map((r) => r.ms);
      const worst = rs.reduce((a, b) => (b.ms > a.ms ? b : a), rs[0]!);

      return {
        hook: rs[0]!.hook,
        event: rs[0]!.event,
        impl: implOf(rs[0]!),
        runs: rs.length,
        p50: percentile(times, 50) ?? 0,
        p95: percentile(times, 95) ?? 0,
        max: Math.max(...times),
        bootP95: percentile(rs.map((r) => r.boot), 95) ?? 0,
        blocked: rs.filter((r) => r.outcome === "block").length,
        errors: rs.filter((r) => r.outcome === "error").length,
        worstStage: dominantStage(worst).stage,
      };
    })
    .sort((a, b) => b.p95 - a.p95 || a.hook.localeCompare(b.hook) || a.event.localeCompare(b.event) || a.impl.localeCompare(b.impl));
}

/** The slowest `limit` runs, each with the stage that dominated it. */
export function worstOffenders(all: readonly WsHookRecord[], limit = 10): Offender[] {
  return all
    .toSorted((a, b) => b.record.ms - a.record.ms || b.record.at - a.record.at)
    .slice(0, limit)
    .map(({ ws, record }) => {
      const d = dominantStage(record);
      const o: Offender = { ws, at: record.at, hook: record.hook, impl: implOf(record), event: record.event, ms: record.ms, stage: d.stage, stageMs: Math.round(d.ms * 10) / 10 };

      if (record.tool) o.tool = record.tool;

      return o;
    });
}

export interface MissingPre {
  /** Tool calls that ended (PostToolUse or its failure). */
  calls: number;
  /** Of those, the ones with no PreToolUse record: the hook that records it was killed or never ran. */
  missing: number;
}

/** Calls that finished with no recorded start. Records of one workspace; `sinceMs` ignores a call whose start the window cut off. */
export function missingPre(records: readonly HistoryRecord[], sinceMs = 0): MissingPre {
  const started = new Set<string>();
  const ended: ClaudeRecord[] = [];

  for (const r of records) {
    if (r.kind !== "claude" || !r.id) continue;

    if (r.event === "PreToolUse") started.add(r.id);
    else if ((r.event === "PostToolUse" || r.event === "PostToolUseFailure") && r.at >= sinceMs) ended.push(r);
  }

  // a PostToolUseFailure for a call the guard blocked has no PostToolUse, but its PreToolUse was recorded: a block comes after the record
  return { calls: ended.length, missing: ended.filter((r) => !started.has(r.id!)).length };
}

/** The shadow comparison: the Rust guard's runs in `all` (every one is a compared call) against the shadow records; undefined when shadow has produced nothing. */
export const shadowOf = (all: readonly WsHookRecord[], records: readonly ShadowRecord[]): ShadowSummary | undefined =>
  shadowSummary(records, all.flatMap(({ record }) => (record.hook === "guard" && record.event === "PreToolUse" && record.impl === "rust" ? [record.at] : [])));

export const sumMissing = (parts: readonly MissingPre[]): MissingPre => ({ calls: parts.reduce((a, p) => a + p.calls, 0), missing: parts.reduce((a, p) => a + p.missing, 0) });

export const msText = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}s` : `${Math.round(n)}ms`);

/** The `--by hooks` text. */
export function hookLines(rows: readonly HookRow[], offenders: readonly Offender[], missing: MissingPre, shadow?: ShadowSummary): string[] {
  if (rows.length === 0) return ["no hook runs recorded yet: they appear as the agent makes tool calls", ...(shadow ? [shadowLine(shadow)] : [])];

  const lines = [`${"hook".padEnd(11)} ${"event".padEnd(18)} ${"impl".padEnd(4)} ${"runs".padStart(6)} ${"p50".padStart(7)} ${"p95".padStart(7)} ${"max".padStart(7)} ${"boot p95".padStart(9)} ${"block".padStart(6)} ${"error".padStart(6)}  worst stage`];

  for (const r of rows) {
    lines.push(`${r.hook.padEnd(11)} ${(r.event || "?").padEnd(18)} ${r.impl.padEnd(4)} ${String(r.runs).padStart(6)} ${msText(r.p50).padStart(7)} ${msText(r.p95).padStart(7)} ${msText(r.max).padStart(7)} ${msText(r.bootP95).padStart(9)} ${String(r.blocked).padStart(6)} ${String(r.errors).padStart(6)}  ${r.worstStage}`);
  }

  lines.push("", "slowest runs:");

  for (const o of offenders) lines.push(`  ${msText(o.ms).padStart(7)}  ${o.ws.slice(0, 24).padEnd(24)} ${o.hook.padEnd(10)} ${o.impl.padEnd(4)} ${(o.event || "?").padEnd(16)} ${(o.tool ?? "").padEnd(10)} ${o.stage} ${msText(o.stageMs)}`);

  lines.push("", `tool calls with no recorded PreToolUse: ${missing.missing} of ${missing.calls}${missing.missing ? " (a hook killed at its timeout, or one that never started)" : ""}`);

  if (shadow) lines.push(shadowLine(shadow));

  return lines;
}
