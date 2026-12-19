import { type DenialSource, type HistoryRecord } from "./history";

/** One case: a source and a rule, across the workspaces it hit. */
export interface DenialRow {
  source: DenialSource;
  rule: string;
  /** The newest record's reason. */
  reason: string;
  count: number;
  /** The workspaces it hit, sorted. */
  workspaces: string[];
  /** The tools and Bash classes it refused, sorted. */
  tools: string[];
  commandClasses: string[];
  firstAt: number;
  lastAt: number;
}

const caseKey = (source: string, rule: string) => `${source}\0${rule}`;

/** Most refused first, then newest, then by rule. */
export const byCount = (a: DenialRow, b: DenialRow) => b.count - a.count || b.lastAt - a.lastAt || a.rule.localeCompare(b.rule);

/** The cases in each workspace's records at or after `since`. */
export function denialRows(workspaces: readonly { ws: string; records: readonly HistoryRecord[] }[], since = 0): DenialRow[] {
  const rows = new Map<string, DenialRow>();

  for (const { ws, records } of workspaces) {
    for (const r of records) {
      if (r.kind !== "denial" || r.at < since) continue;
      const key = caseKey(r.source, r.rule);
      const row = rows.get(key) ?? { source: r.source, rule: r.rule, reason: r.reason, count: 0, workspaces: [], tools: [], commandClasses: [], firstAt: r.at, lastAt: r.at };

      if (r.at >= row.lastAt) row.reason = r.reason;
      row.count++;
      row.firstAt = Math.min(row.firstAt, r.at);
      row.lastAt = Math.max(row.lastAt, r.at);

      if (!row.workspaces.includes(ws)) row.workspaces.push(ws);

      if (!row.tools.includes(r.tool)) row.tools.push(r.tool);

      if (r.cls && !row.commandClasses.includes(r.cls)) row.commandClasses.push(r.cls);
      rows.set(key, row);
    }
  }

  return [...rows.values()].map((r) => ({ ...r, workspaces: r.workspaces.sort(), tools: r.tools.sort(), commandClasses: r.commandClasses.sort() })).sort(byCount);
}
