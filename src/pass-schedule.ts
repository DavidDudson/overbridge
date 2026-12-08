/** The server's background passes, run together in one child so they share one process scan. */
export type PassName = "usage" | "reclaim" | "reap" | "priority";

/**
 * Run order: the usage sample first, since reclaim and its machine loop read it; reap before reclaim, so reap's process
 * list is not read stale after reclaim has ended build trees.
 */
export const PASS_ORDER: readonly PassName[] = ["usage", "reap", "reclaim", "priority"];

export type PassEvery = Readonly<Record<PassName, number>>;

/** A tick may fire a little early; a pass within this of its beat still counts as due. */
export const TICK_SLACK_MS = 1_000;

export const isPassName = (s: string): s is PassName => PASS_ORDER.some((p) => p === s);

/** The passes whose beat has come, in run order; a pass never run (no entry in `last`) is due. */
export function duePasses(every: PassEvery, last: Partial<Record<PassName, number>>, now: number): PassName[] {
  return PASS_ORDER.filter((p) => {
    const at = last[p];

    return at === undefined || now - at >= every[p] - TICK_SLACK_MS;
  });
}
