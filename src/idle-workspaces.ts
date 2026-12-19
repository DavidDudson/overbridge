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

export interface IdleWorkspace {
  ws: string;
  /** Whole days since the last turn (or since creation when there never was one). */
  idleDays: number;
  /** Epoch ms of the last turn; absent when there never was one. */
  lastTurnAt?: number;
}
