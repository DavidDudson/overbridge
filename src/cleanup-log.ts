import { GROUP_OF, Stage, StageGroup, STAGES } from "./progress";
import { type State, withState } from "./state";
import type { TopCache } from "./top";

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
  pr?: PrFate;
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

export const PrFate = { Open: "open", Merged: "merged" } as const;

export type PrFate = (typeof PrFate)[keyof typeof PrFate];

export const prFateOf = (cache: Pick<TopCache, "merged" | "prsOpen">): PrFate | undefined => {
  if (cache.merged !== undefined) {
    return PrFate.Merged;
  }

  return cache.prsOpen === true ? PrFate.Open : undefined;
};

export type FinishFacts = Pick<CleanupRecord, "stage" | "pr">;

export const withFacts = (record: CleanupRecord, facts: FinishFacts): CleanupRecord => {
  const staged = facts.stage === undefined ? record : { ...record, stage: facts.stage };

  return facts.pr === undefined ? staged : { ...staged, pr: facts.pr };
};

export const lastStage = (record: Pick<CleanupRecord, "stage">): Stage | undefined => STAGES.find((s) => s === record.stage);

export const FinishedAs = { Merged: "merged", PrOpen: "PR open", Abandoned: "abandoned", Unknown: "unknown" } as const;

export type FinishedAs = (typeof FinishedAs)[keyof typeof FinishedAs];

export function finishedAs(record: Pick<CleanupRecord, "cause" | "stage" | "pr">): FinishedAs {
  const stage = lastStage(record);

  if (record.cause === CleanupCause.Merged || record.pr === PrFate.Merged || stage === Stage.Merged) {
    return FinishedAs.Merged;
  }

  if (record.pr === PrFate.Open) {
    return FinishedAs.PrOpen;
  }

  if (stage === undefined) {
    return FinishedAs.Unknown;
  }

  return GROUP_OF[stage] === StageGroup.Local ? FinishedAs.Abandoned : FinishedAs.PrOpen;
}

export const RECENTLY_FINISHED_MAX = 5;

export const recentlyFinished = (log: readonly CleanupRecord[], live: ReadonlySet<string>): CleanupRecord[] =>
  log
    .filter((r) => r.outcome === CleanupOutcome.Removed && !live.has(r.ws))
    .toReversed()
    .filter((r, i, newestFirst) => newestFirst.findIndex((o) => o.ws === r.ws) === i)
    .slice(0, RECENTLY_FINISHED_MAX);
