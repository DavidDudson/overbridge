import type { EngineErrorRecord, HistoryRecord } from "./history";

// The fold of `engine-error` records (`src/engine-error.ts`) into one row per fingerprint, for the Stats errors view, `overbridge history --by errors`,
// the export and the new-errors hint. Pure; imports types only.

export interface ErrorRow {
  fp: string;
  component: string;
  message: string;
  /** Occurrences in the window: the sum of the records' counts. */
  count: number;
  firstAt: number;
  lastAt: number;
  /** Workspaces it affected, sorted. */
  workspaces: string[];
  /** The stack of the newest record that had one. */
  stack?: string;
  frame?: string;
  /** The build of the newest record. */
  build?: string;
  /** Whether any occurrence took the process down. */
  fatal: boolean;
  /** The operation of the newest record that had one. */
  op?: EngineErrorRecord["op"];
}

const isEngineError = (r: HistoryRecord): r is EngineErrorRecord => r.kind === "engine-error";

/** Occurrences recorded after `seenAt` (epoch ms): what the footer and sidebar hint count as new. */
export const newErrorCount = (records: readonly HistoryRecord[], seenAt: number): number => records.filter(isEngineError).filter((r) => r.at > seenAt).reduce((n, r) => n + r.count, 0);

const agoText = (ms: number): string => {
  const m = Math.max(0, Math.floor(ms / 60_000));

  return m < 60 ? `${m}m` : m < 1440 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`;
};

/** A table row for `history --by errors` and the view: component, count, last seen, message. */
export const errorLine = (r: ErrorRow, now = Date.now()): string => `${r.component.slice(0, 16).padEnd(16)} ${`${r.count}x`.padStart(7)} ${`${r.workspaces.length} ws`.padStart(6)}  last ${agoText(now - r.lastAt).padStart(3)}  ${r.message.slice(0, 80)}`;
