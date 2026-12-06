import { type State, withState } from "./state";

/** How a finished workspace removal ended. */
export const CleanupOutcome = { Removed: "removed", Failed: "failed" } as const;

export type CleanupOutcome = (typeof CleanupOutcome)[keyof typeof CleanupOutcome];

/** What removed a workspace: the Cleanup button, the merged-PR sweep, the session-end reaper, a sidebar kill, the watch, or an idle workspace the pressure loop paused too long. */
export const CleanupCause = { Cleanup: "cleanup", Merged: "merged", SessionEnded: "session-ended", Kill: "kill", Watching: "watching", Paused: "paused" } as const;

export type CleanupCause = (typeof CleanupCause)[keyof typeof CleanupCause];

/** One finished removal, kept in state so every sidebar can list it. */
export type CleanupRecord = {
  ws: string;
  /** The sidebar label the workspace had, since its top cache goes with it. */
  label: string;
  atMs: number;
  outcome: CleanupOutcome;
  cause: CleanupCause;
};

/** Records kept in state; older ones drop off. */
export const CLEANUP_LOG_LIMIT = 20;

/** `log` with `record` added, newest last, capped at `CLEANUP_LOG_LIMIT`. */
export const appendCleanup = (log: readonly CleanupRecord[], record: CleanupRecord): CleanupRecord[] => [...log, record].slice(-CLEANUP_LOG_LIMIT);

/** Add `record` to the cleanup log in state. */
export function recordCleanup(record: CleanupRecord) {
  withState((s: State) => {
    s.cleanups = appendCleanup(s.cleanups ?? [], record);
  });
}
