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
