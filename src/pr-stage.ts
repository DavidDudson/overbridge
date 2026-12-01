import type { CiState } from "./pr-look";
import type { Color } from "./term";

/**
 * Where one of my PRs stands, and the one thing to do about it. Pure: the list sections, its Next column, the keys it
 * offers and the sidebar badge all read this, so they agree. Fields are optional because an older cache lacks the newer ones.
 */
export interface StageInput {
  draft: boolean;
  mergeable?: string | undefined;
  /** GitHub's `mergeStateStatus`. */
  mergeState?: string | undefined;
  ci?: CiState | undefined;
  decision?: string | undefined;
  /** Unresolved review threads opened by people. */
  humanThreads?: number | undefined;
  /** A reviewer is asked and has not answered. */
  reviewRequested?: boolean | undefined;
  /** In GitHub's merge queue. */
  queued?: boolean | undefined;
  /** Auto-merge is on. */
  autoMerge?: boolean | undefined;
  merged?: boolean | undefined;
}

/** Stages, in the order the list shows them: what needs me first. */
export const Stage = {
  Conflict: "conflict",
  Failing: "failing",
  Changes: "changes",
  Behind: "behind",
  Draft: "draft",
  Running: "running",
  Review: "review",
  Ready: "ready",
  Queued: "queued",
  Merged: "merged",
} as const;

export type Stage = (typeof Stage)[keyof typeof Stage];

export const STAGES: readonly Stage[] = Object.values(Stage);

export interface StageLook {
  icon: string;
  /** The second glyph of a pulse, same width as `icon`. */
  alt?: string;
  color: Color;
  title: string;
  /** Orders badge icons, lowest first. */
  rank: number;
}

export const STAGE_LOOK: Record<Stage, StageLook> = {
  conflict: { icon: "💥", alt: "🔥", color: "red", title: "Conflicting", rank: 0 },
  failing: { icon: "❌", color: "red", title: "Checks failing", rank: 1 },
  changes: { icon: "🔴", color: "red", title: "Changes requested", rank: 2 },
  behind: { icon: "🔄", color: "yellow", title: "Behind base", rank: 3 },
  draft: { icon: "⚪", color: "grey", title: "Draft", rank: 4 },
  running: { icon: "🟡", color: "yellow", title: "Checks running", rank: 5 },
  review: { icon: "👀", color: "yellow", title: "Needs review", rank: 6 },
  ready: { icon: "🟢", color: "green", title: "Ready to merge", rank: 7 },
  queued: { icon: "🚦", color: "blue", title: "Merge queue", rank: 8 },
  merged: { icon: "🟣", color: "purple", title: "Merged", rank: 9 },
};

/** A thing the panel can do to a PR. */
export const PrAction = { Merge: "merge", Ready: "ready", Update: "update", Rerun: "rerun", Auto: "auto", NoAuto: "no-auto" } as const;

export type PrAction = (typeof PrAction)[keyof typeof PrAction];

/** The key for each action, and its legend word. Pane-only keys, so `keys.ts` (whose keys buttons must avoid) is untouched. */
export const ACTION_KEY: Record<PrAction, { key: string; word: string }> = {
  merge: { key: "m", word: "merge" },
  ready: { key: "y", word: "ready" },
  update: { key: "u", word: "update branch" },
  rerun: { key: "R", word: "rerun failed" },
  auto: { key: "A", word: "auto-merge" },
  "no-auto": { key: "A", word: "stop auto-merge" },
};

/** The first stage that applies; the order is the list's order, with merged and queued checked first as they end the story. */
export function stageOf(p: StageInput): Stage {
  if (p.merged) return Stage.Merged;

  if (p.queued || p.autoMerge) return Stage.Queued;

  if (p.mergeable === "CONFLICTING" || p.mergeState === "DIRTY") return Stage.Conflict;

  if (p.ci === "failure") return Stage.Failing;

  if (p.decision === "CHANGES_REQUESTED" || (p.humanThreads ?? 0) > 0) return Stage.Changes;

  if (p.mergeState === "BEHIND") return Stage.Behind;

  if (p.draft) return Stage.Draft;

  if (p.ci === "pending") return Stage.Running;

  if (p.decision === "REVIEW_REQUIRED" || p.mergeState === "BLOCKED") return Stage.Review;

  return Stage.Ready;
}

/** The actions that make sense for a PR now. */
export function actionsOf(p: StageInput): PrAction[] {
  const stage = stageOf(p);
  const out: PrAction[] = [];

  if (stage === Stage.Ready) out.push(PrAction.Merge);

  if (stage === Stage.Behind) out.push(PrAction.Update);

  if (stage === Stage.Failing) out.push(PrAction.Rerun);

  if (p.draft && !p.merged) out.push(PrAction.Ready);

  if (stage === Stage.Running || stage === Stage.Review || stage === Stage.Ready) out.push(PrAction.Auto);

  if (stage === Stage.Queued && p.autoMerge && !p.queued) out.push(PrAction.NoAuto);

  return out;
}

/** The recommended next step in words, for the Next column. */
export function nextOf(p: StageInput): string {
  switch (stageOf(p)) {
    case Stage.Merged:
      return "done";
    case Stage.Queued:
      return p.queued ? "in merge queue" : "auto-merge on";
    case Stage.Conflict:
      return "fix conflicts";
    case Stage.Failing:
      return "rerun or fix CI";
    case Stage.Changes:
      return p.decision === "CHANGES_REQUESTED" ? "address review" : `reply to ${p.humanThreads} thread${p.humanThreads === 1 ? "" : "s"}`;
    case Stage.Behind:
      return "update branch";
    case Stage.Draft:
      return p.ci === "pending" ? "wait: CI" : "mark ready";
    case Stage.Running:
      return "wait: CI";
    case Stage.Review:
      if (p.decision !== "REVIEW_REQUIRED") return "blocked by rules";

      return p.reviewRequested ? "wait: reviewer" : "request review";
    case Stage.Ready:
      return "merge";
  }
}

/** Whether the next step is mine to take, as opposed to waiting on CI or a reviewer. */
export const needsMe = (p: StageInput): boolean => {
  const stage = stageOf(p);

  if (stage === Stage.Merged || stage === Stage.Queued || stage === Stage.Running) return false;

  return !(stage === Stage.Review && p.reviewRequested === true && p.decision === "REVIEW_REQUIRED") && !(stage === Stage.Draft && p.ci === "pending");
};

/** Rows grouped by stage, in list order, keeping each group's row order. Empty stages are left out. */
export function sectionsOf<T extends StageInput>(rows: readonly T[]): { stage: Stage; rows: T[] }[] {
  return STAGES.flatMap((stage) => {
    const inStage = rows.filter((r) => stageOf(r) === stage);

    return inStage.length ? [{ stage, rows: inStage }] : [];
  });
}
