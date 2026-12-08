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

export const isEngineError = (r: HistoryRecord): r is EngineErrorRecord => r.kind === "engine-error";

/** One row per fingerprint over the records at or after `since`, most occurrences first, then newest. */
export function errorRows(records: readonly HistoryRecord[], since = 0): ErrorRow[] {
  const rows = new Map<string, ErrorRow>();
  const ordered = records.filter(isEngineError).filter((r) => r.at >= since).sort((a, b) => a.at - b.at);

  for (const r of ordered) {
    const row = rows.get(r.fp) ?? { fp: r.fp, component: r.component, message: r.message, count: 0, firstAt: r.at, lastAt: r.at, workspaces: [], fatal: false };

    row.count += r.count;
    row.lastAt = Math.max(row.lastAt, r.at);
    row.firstAt = Math.min(row.firstAt, r.at);
    row.message = r.message;

    if (r.ws && !row.workspaces.includes(r.ws)) row.workspaces = [...row.workspaces, r.ws].sort();

    if (r.stack) row.stack = r.stack;

    if (r.frame) row.frame = r.frame;

    if (r.build) row.build = r.build;

    if (r.op) row.op = r.op;

    if (r.fatal) row.fatal = true;
    rows.set(r.fp, row);
  }

  return [...rows.values()].sort((a, b) => b.count - a.count || b.lastAt - a.lastAt || a.fp.localeCompare(b.fp));
}

/** Occurrences recorded after `seenAt` (epoch ms): what the footer and sidebar hint count as new. */
export const newErrorCount = (records: readonly HistoryRecord[], seenAt: number): number => records.filter(isEngineError).filter((r) => r.at > seenAt).reduce((n, r) => n + r.count, 0);

const agoText = (ms: number): string => {
  const m = Math.max(0, Math.floor(ms / 60_000));

  return m < 60 ? `${m}m` : m < 1440 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`;
};

/** A table row for `history --by errors` and the view: component, count, last seen, message. */
export const errorLine = (r: ErrorRow, now = Date.now()): string => `${r.component.slice(0, 16).padEnd(16)} ${`${r.count}x`.padStart(7)} ${`${r.workspaces.length} ws`.padStart(6)}  last ${agoText(now - r.lastAt).padStart(3)}  ${r.message.slice(0, 80)}`;

export const errorTableLines = (rows: readonly ErrorRow[], now = Date.now()): string[] => rows.map((r) => errorLine(r, now));
