/** `branch.unique`: stamp a proposed branch name only on a collision (default), on every proposal, or never. */
export type UniqueMode = "collision" | "always" | "never";

export const UNIQUE_MODES: readonly UniqueMode[] = ["collision", "always", "never"];

export const isUniqueMode = (v: string): v is UniqueMode => UNIQUE_MODES.some((m) => m === v);
