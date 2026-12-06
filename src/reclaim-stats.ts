import type { HistoryRecord, ReclaimRecord } from "./history";

/** What the @perf dashboard shows of the reclaimer: per workspace, how often it ended a build/test tree and why. Pure. */

export interface ReclaimRow {
  ws: string;
  count: number;
  cpu: number;
  memory: number;
  /** Epoch ms of the latest reclaim, and what it ended. */
  lastAt: number;
  last: string;
}

/** The reclaim rows of each workspace's records at or after `since`, most recent first. */
export function reclaimRows(workspaces: readonly { ws: string; records: readonly HistoryRecord[] }[], since = 0): ReclaimRow[] {
  return workspaces
    .flatMap(({ ws, records }): ReclaimRow[] => {
      const list = records.filter((r): r is ReclaimRecord => r.kind === "reclaim" && r.at >= since);
      const newest = list.reduce<ReclaimRecord | undefined>((a, r) => (!a || r.at > a.at ? r : a), undefined);

      return newest ? [{ ws, count: list.length, cpu: list.filter((r) => r.reason === "cpu").length, memory: list.filter((r) => r.reason === "memory").length, lastAt: newest.at, last: newest.killed[0] ?? "" }] : [];
    })
    .sort((a, b) => b.lastAt - a.lastAt);
}

/** One line per workspace: `ws  3 reclaims (2 cpu, 1 memory)  last: nx run web:build`. */
export function reclaimLines(rows: readonly ReclaimRow[]): string[] {
  return rows.map((r) => `${r.ws.padEnd(28).slice(0, 28)} ${String(r.count).padStart(3)} reclaim${r.count === 1 ? " " : "s"} (${r.cpu} cpu, ${r.memory} memory)  last: ${r.last.slice(0, 60)}`);
}
