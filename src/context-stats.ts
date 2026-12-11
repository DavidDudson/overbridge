/**
 * What each tool call, turn and load added to the context, folded from the `context` records the hook writes. Pure.
 * `contextByCall` is the join the views use (a call's `id` ties it to its `ClaudeRecord`s); `contextLines` is
 * `overbridge history --by context`.
 */
import { callRows, contextByCall } from "./call-stats";
import type { ContextCall } from "./context-track";
import type { HistoryRecord } from "./history";

/** Tokens as `850`, `3.4k`, `12k`, `1.2M`; `-` when unknown. A column cell and a tally line both use it. */
export function tokenText(n: number | undefined): string {
  if (n === undefined) return "-";

  const abs = Math.abs(n);

  if (abs < 1000) return String(n);

  if (abs < 10_000) return `${(n / 1000).toFixed(1)}k`;

  if (abs < 1_000_000) return `${Math.round(n / 1000)}k`;

  return `${(n / 1_000_000).toFixed(1)}M`;
}

/** What a call added, signed (`+3.4k`), for a column; `-` when unknown. */
export const addedText = (c: Pick<ContextCall, "added"> | undefined) => (c?.added === undefined ? "-" : `+${tokenText(c.added)}`);

/**
 * The context of each check run: that of the Bash call it ran in (the one whose span holds the run's end, the latest start
 * when several do), keyed by the run's end time. A run with no recorded call is left out.
 */
export function contextByCheck(ws: string, records: readonly HistoryRecord[]): Map<number, ContextCall> {
  const contexts = contextByCall(records);
  const out = new Map<number, ContextCall>();

  if (!contexts.size) return out;
  const bash = callRows(ws, records).filter((c) => c.tool === "Bash");

  for (const r of records) {
    if (r.kind !== "check") continue;
    const call = bash.findLast((c) => c.start <= r.at && r.at <= c.end);
    const ctx = call && contexts.get(call.id);

    if (ctx) out.set(r.at, ctx);
  }

  return out;
}

export interface ToolContextTally {
  key: string;
  calls: number;
  /** Total and largest tokens added. */
  added: number;
  max: number;
}

export interface LoadTally {
  kind: string;
  src: string;
  loads: number;
  tokens: number;
}

export interface TurnContextTally {
  turns: number;
  /** Turns whose start was known, their total growth and their largest. */
  measured: number;
  added: number;
  max: number;
  peak: number;
}

export interface ContextView {
  tools: ToolContextTally[];
  loads: LoadTally[];
  turns: TurnContextTally;
}

/** Context added by tool (Bash by its pattern or label), by load source, and per turn, most first. */
export function contextView(ws: readonly { ws: string; records: readonly HistoryRecord[] }[]): ContextView {
  const tools = new Map<string, ToolContextTally>();
  const loads = new Map<string, LoadTally>();
  const turns: TurnContextTally = { turns: 0, measured: 0, added: 0, max: 0, peak: 0 };

  for (const { ws: name, records } of ws) {
    const contexts = contextByCall(records);
    const rows = callRows(name, records);

    for (const row of rows) {
      const added = contexts.get(row.id)?.added;

      if (added === undefined) continue;
      const key = row.tool === "Bash" ? (row.pattern ?? (row.label ? `(${row.label})` : "Bash")) : row.tool;
      const t = tools.get(key) ?? { key, calls: 0, added: 0, max: 0 };
      t.calls++;
      t.added += added;
      t.max = Math.max(t.max, added);
      tools.set(key, t);
    }

    for (const r of records) {
      if (r.kind !== "context") continue;
      turns.turns++;
      turns.peak = Math.max(turns.peak, r.end);

      if (r.added !== undefined) {
        turns.measured++;
        turns.added += r.added;
        turns.max = Math.max(turns.max, r.added);
      }

      for (const l of r.loads) {
        const k = `${l.kind}\0${l.src}`;
        const t = loads.get(k) ?? { kind: l.kind, src: l.src, loads: 0, tokens: 0 };
        t.loads++;
        t.tokens += l.tokens;
        loads.set(k, t);
      }
    }
  }

  return { tools: [...tools.values()].sort((a, b) => b.added - a.added), loads: [...loads.values()].sort((a, b) => b.tokens - a.tokens), turns };
}

const LIMIT = 15;

/** `overbridge history --by context` as text. */
export function contextLines(view: ContextView, limit = LIMIT): string[] {
  const { tools, loads, turns } = view;

  if (!turns.turns && !tools.length) return ["no context recorded yet: it fills as turns stop"];

  const lines = [`turns: ${turns.turns}, peak context ${tokenText(turns.peak)}${turns.measured ? `, growth per turn mean ${tokenText(Math.round(turns.added / turns.measured))}, largest ${tokenText(turns.max)}` : ""}`, "", "added by tool call (estimated):"];

  for (const t of tools.slice(0, limit)) lines.push(`  ${t.key.slice(0, 44).padEnd(44)} ${String(t.calls).padStart(5)}× ${tokenText(t.added).padStart(7)} total ${tokenText(Math.round(t.added / t.calls)).padStart(7)} mean ${tokenText(t.max).padStart(7)} max`);

  if (loads.length) {
    lines.push("", "loaded by source (estimated from the text):");

    for (const l of loads.slice(0, limit)) lines.push(`  ${l.kind.padEnd(8)} ${l.src.slice(0, 60).padEnd(60)} ${String(l.loads).padStart(4)}× ${tokenText(l.tokens).padStart(7)}`);
  }

  return lines;
}
