import type { HistoryRecord } from "./history";

/**
 * Workspaces that hold a claim and have not had a turn in a while: candidates for `overbridge icebox`. A turn is a prompt
 * or a stop the agent hook recorded; a workspace that never had one counts from its creation.
 */

/** The time of the workspace's newest prompt or stop in `records`, epoch ms. */
export function lastTurnAt(records: readonly HistoryRecord[]): number | undefined {
  let last: number | undefined;

  for (const r of records) {
    if (r.kind === "claude" && (r.event === "Stop" || r.event === "UserPromptSubmit") && (last === undefined || r.at > last)) last = r.at;
  }

  return last;
}

/** What is known of one workspace that holds a claim. */
export interface ClaimedWorkspace {
  ws: string;
  /** ISO time it was created. */
  created?: string | undefined;
  lastTurnAt?: number | undefined;
  /** Already iceboxed or being removed: not a candidate. */
  paused?: boolean;
}

export interface IdleWorkspace {
  ws: string;
  /** Whole days since the last turn (or since creation when there never was one). */
  idleDays: number;
  /** Epoch ms of the last turn; absent when there never was one. */
  lastTurnAt?: number;
}

const DAY_MS = 86_400_000;

/** The claimed workspaces with no turn in `days` days, the idlest first. A workspace with no turn and no creation time is not listed: nothing says how long it has idled. */
export function idleWorkspaces(list: readonly ClaimedWorkspace[], now: number, days: number): IdleWorkspace[] {
  const out: IdleWorkspace[] = [];

  for (const w of list) {
    if (w.paused) continue;
    const created = w.created === undefined ? Number.NaN : Date.parse(w.created);
    const since = w.lastTurnAt ?? (Number.isNaN(created) ? undefined : created);

    if (since === undefined || now - since < days * DAY_MS) continue;
    const row: IdleWorkspace = { ws: w.ws, idleDays: Math.floor((now - since) / DAY_MS) };

    if (w.lastTurnAt !== undefined) row.lastTurnAt = w.lastTurnAt;
    out.push(row);
  }

  return out.sort((a, b) => b.idleDays - a.idleDays || a.ws.localeCompare(b.ws));
}
