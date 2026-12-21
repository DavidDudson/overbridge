/** Why a queued check had not started yet, per `waitForStart` poll. Imports nothing, so `history.ts` stays hook-light. */
const WaitCause = {
  /** A ticket ahead had not started (queue order). */
  Queue: "queue",
  /** A ticket ahead had not started, and one of those was a heavy ticket held by `heavy-max-parallel`. */
  HeadOfLine: "headOfLine",
  /** `max-parallel` runs were going. */
  Parallel: "parallel",
  /** This ticket is heavy and `heavy-max-parallel` heavy runs were going. */
  Heavy: "heavy",
  Load: "load",
  Cpu: "cpu",
  Overhead: "overhead",
  Detached: "detached",
} as const;

type WaitCause = (typeof WaitCause)[keyof typeof WaitCause];

/** Ms waited per cause; a cause with no wait is absent. */
export type WaitsMs = Partial<Record<WaitCause, number>>;

