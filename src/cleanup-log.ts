import { GROUP_OF, Stage, STAGE_LABEL, StageGroup } from "./progress";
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
  stage?: Stage;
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

export const FinishedAs = { Merged: "merged", PrOpen: "PR open", Abandoned: "abandoned", Failed: "removal failed", Unknown: "unknown" } as const;

export type FinishedAs = (typeof FinishedAs)[keyof typeof FinishedAs];

export function finishedAs(record: Pick<CleanupRecord, "outcome" | "cause" | "stage">): FinishedAs {
  if (record.outcome === CleanupOutcome.Failed) {
    return FinishedAs.Failed;
  }

  if (record.cause === CleanupCause.Merged || record.stage === Stage.Merged) {
    return FinishedAs.Merged;
  }

  if (record.stage === undefined) {
    return FinishedAs.Unknown;
  }

  return GROUP_OF[record.stage] === StageGroup.Local ? FinishedAs.Abandoned : FinishedAs.PrOpen;
}

export function finishedText(record: Pick<CleanupRecord, "outcome" | "cause" | "stage">): string {
  const as = finishedAs(record);

  switch (as) {
    case FinishedAs.Unknown:
      return record.cause;
    case FinishedAs.PrOpen:
    case FinishedAs.Abandoned:
      return record.stage === undefined ? as : `${as} · ${STAGE_LABEL[record.stage]}`;
    default:
      return as;
  }
}

export const RECENTLY_FINISHED_MAX = 5;

export const recentlyFinished = (log: readonly CleanupRecord[], live: ReadonlySet<string>): CleanupRecord[] =>
  log
    .toReversed()
    .filter((r, i, newestFirst) => !live.has(r.ws) && newestFirst.findIndex((o) => o.ws === r.ws) === i)
    .slice(0, RECENTLY_FINISHED_MAX);
