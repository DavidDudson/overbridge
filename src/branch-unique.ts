/** `branch.unique`: stamp a proposed branch name only on a collision (default), on every proposal, or never. */
export type UniqueMode = "collision" | "always" | "never";

export const UNIQUE_MODES: readonly UniqueMode[] = ["collision", "always", "never"];

export const isUniqueMode = (v: string): v is UniqueMode => UNIQUE_MODES.some((m) => m === v);

const STAMP_WIDTH = 6;

/** Minutes since the Unix epoch (UTC) in base 36, left-padded to six characters. */
export function branchStamp(nowMs: number): string {
  return Math.floor(nowMs / 60_000).toString(36).padStart(STAMP_WIDTH, "0");
}

/** What is known about the deterministic branch name of an item. */
export interface BranchFacts {
  /** The branch exists locally or on origin. */
  exists: boolean;
  openPr: boolean;
  mergedPr: boolean;
  /** A workspace holds it. */
  claimed: boolean;
  /** Commits it holds that the default branch lacks; undefined when git cannot tell. */
  ahead: number | undefined;
}

/** An item's live branch: an open PR, a claim, or commits ahead of the default branch that no merged PR already took. */
export function isLive(f: BranchFacts): boolean {
  if (f.openPr || f.claimed) return true;

  if (!f.exists || f.mergedPr) return false;

  return f.ahead === undefined || f.ahead > 0;
}

/** Whether the proposal gets a stamp. `force` is `start --unique`. */
export function needsStamp(mode: UniqueMode, f: BranchFacts, force = false): boolean {
  if (force || mode === "always") return true;

  return mode === "collision" && f.exists && !isLive(f);
}
