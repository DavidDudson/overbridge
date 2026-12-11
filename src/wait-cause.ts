/** Why a queued check had not started yet, per `waitForStart` poll. Imports nothing, so `history.ts` stays hook-light. */
export const WaitCause = {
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

export type WaitCause = (typeof WaitCause)[keyof typeof WaitCause];

export const WAIT_CAUSES: readonly WaitCause[] = Object.values(WaitCause);

/** Ms waited per cause; a cause with no wait is absent. */
export type WaitsMs = Partial<Record<WaitCause, number>>;

/** `a` plus `b`, cause by cause. */
export const addWaits = (a: WaitsMs, b: WaitsMs): WaitsMs =>
  Object.fromEntries(WAIT_CAUSES.flatMap((c) => {
    const ms = (a[c] ?? 0) + (b[c] ?? 0);

    return ms > 0 ? [[c, ms]] : [];
  }));

/** Wait the heavy slot caused: the heavy check's own wait for it, plus light checks queued behind a held heavy one. */
export const heavyWaitMs = (w: WaitsMs) => (w[WaitCause.Heavy] ?? 0) + (w[WaitCause.HeadOfLine] ?? 0);

/** Every ms in `w`. */
export const totalWaitMs = (w: WaitsMs) => WAIT_CAUSES.reduce((sum, c) => sum + (w[c] ?? 0), 0);
